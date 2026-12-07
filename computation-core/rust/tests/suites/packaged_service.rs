use super::*;
use std::fs;

fn ps(dir: &Path) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.current_dir(dir)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive"])
        // Do not inherit PowerShell 7 module paths in Windows PowerShell 5.1.
        .env_remove("PSModulePath")
        .env_remove("MOT_CORE_TOKEN")
        .env_remove("MOT_COMPANION_TOKEN")
        .env_remove("MOT_RANKER_ADDR");
    cmd
}
fn output(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn packaged_service_lifecycle() {
    let (dir, packed, files) = pack();
    let hash = output(ps(&dir).args([
        "-Command",
        "(Get-FileHash -LiteralPath ./mot-companiond.exe -Algorithm SHA256).Hash",
    ]));
    check_lifecycle(dir, packed, files.len(), hash);
}

fn pack() -> (
    std::path::PathBuf,
    std::path::PathBuf,
    Vec<std::ffi::OsString>,
) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = db_path().with_extension("local-kit");
    let exe = Path::new(env!("CARGO_BIN_EXE_mot-companiond"));
    output(
        ps(root)
            .args(["-File", "pack-local.ps1", "-Executable"])
            .arg(exe)
            .arg("-Destination")
            .arg(&dir),
    );
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(
        files,
        ["LOCAL.md", "control.ps1", "mot-companiond.exe"].map(std::ffi::OsString::from)
    );
    let packed = dir.join("mot-companiond.exe");
    assert_eq!(fs::read(exe).unwrap(), fs::read(&packed).unwrap());
    (dir, packed, files)
}

fn check_lifecycle(
    dir: std::path::PathBuf,
    packed: std::path::PathBuf,
    files: usize,
    hash: String,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let mut grants = 0;
        serve(listener, |op, v| match op {
            "context.pull" => {
                v["rev"] = json!(1);
                v["state_brief"]["trial"] = json!({"turn":0,"status":"playing","remaining":2,"legal":["校表","登站"],"objective":"气压表可能有偏差，确定绳长","state":{"站":0,"表":-1}});
            }
            "session.authorize" => grants += 1,
            "session.heartbeat" | "session.close" => (),
            _ => panic!("unexpected operation: {op}"),
        });
        grants
    });
    let db = dir.join("isolated.sqlite");
    let mut cmd = Command::new(packed);
    cmd.current_dir(&dir)
        .arg("start")
        .env("MOT_ASSIST_MODE", "confirm_only")
        .env("MOT_LONG_TERM_MEMORY", "off");
    let mut d = Daemon::launch(cmd, addr, &db);
    let control = |op: &str| -> Value {
        let line=output(ps(&dir).env("MOT_LISTEN",d.1.to_string())
            .env("MOT_COMPANION_TOKEN","local-test-control-key-32-characters")
            .env("MOT_TEST_OP",op)
            .args(["-Command","$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); & ./control.ps1 $env:MOT_TEST_OP | ConvertTo-Json -Compress"]));
        serde_json::from_str(&line).unwrap()
    };
    let health = control("health");
    assert_eq!(health["authorized"], true);
    assert_eq!(health["lifecycle"], "active");
    let status = control("status");
    assert_eq!(status["mode"], "confirm_only");
    assert_eq!(status["memory"], "off");
    let answer = control("ask_next");
    assert_eq!(answer["choice"], "校表");
    assert!(answer["why"].as_str().unwrap().contains("偏差") && answer.get("ticket").is_none());
    assert_eq!(control("stop")["stopped"], true);
    let exit = d.0.wait().unwrap().code();
    assert_eq!(exit, Some(0));
    drop(TcpStream::connect(addr).unwrap());
    assert_eq!(worker.join().unwrap(), 1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), files);
    let receipt = dir.with_extension("local-kit-receipt.json");
    fs::write(&receipt,serde_json::to_vec_pretty(&json!({"scope":"real packaged Rust daemon and PowerShell client; synthetic loopback Hub","sha256":hash.trim(),"kit":dir.file_name().unwrap().to_str(),"mode":status["mode"],"memory":status["memory"],"lifecycle":health["lifecycle"],"authorized":health["authorized"],"choice":answer["choice"],"why":answer["why"],"daemon_exit":exit,"chat_sends":0,"queue_submits":0,"package_files":files})).unwrap()).unwrap();
    println!("local_kit_receipt={}", receipt.display());
}

#[test]
fn packaged_service_port_conflict_recovery() {
    use std::time::{Duration, Instant};
    let (dir, exe, files) = pack();
    let owner = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = owner.local_addr().unwrap();
    let hub = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = hub.local_addr().unwrap();
    let clean = || {
        let mut found: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        found.sort();
        assert_eq!(found, files);
    };
    let start = || {
        Daemon(
            Command::new(&exe)
                .current_dir(&dir)
                .arg("start")
                .env(
                    "MOT_COMPANION_TOKEN",
                    "local-test-control-key-32-characters",
                )
                .env("MOT_CORE_TOKEN", "synthetic-credential")
                .env("MOT_CORE_ADDR", addr.to_string())
                .env("MOT_LISTEN", port.to_string())
                .env("MOT_SLOT", "trial")
                .env("MOT_ASSIST_MODE", "confirm_only")
                .env("MOT_LONG_TERM_MEMORY", "off")
                .env("MOT_MEMORY_DB", dir.join("isolated.sqlite"))
                .env_remove("MOT_RANKER_ADDR")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
            port,
        )
    };
    let mut failed = start();
    let deadline = Instant::now() + Duration::from_secs(5);
    let failure = loop {
        if let Some(status) = failed.0.try_wait().unwrap() {
            break status.code();
        }
        assert!(
            Instant::now() < deadline,
            "occupied-port startup did not exit"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(failure, Some(1));
    let mut stderr = String::new();
    failed
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(stderr.contains("10048"), "expected WSAEADDRINUSE: {stderr}");
    let mut stdout = String::new();
    failed
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(stdout.is_empty());
    clean();
    hub.set_nonblocking(true).unwrap();
    assert_eq!(
        hub.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    hub.set_nonblocking(false).unwrap();
    // The original socket, not just another listener on this address, replies.
    let mut client = TcpStream::connect(port).unwrap();
    let (mut original, peer) = owner.accept().unwrap();
    assert_eq!(client.local_addr().unwrap(), peer);
    original.write_all(b"owner").unwrap();
    let mut buf = [0; 5];
    client.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"owner");
    drop(client);
    drop(original);
    drop(owner);

    let worker = thread::spawn(move || {
        let (mut opened, mut closed) = (0, 0);
        serve(hub, |op, _| match op {
            "session.authorize" => opened += 1,
            "session.close" => closed += 1,
            "session.heartbeat" | "context.pull" => (),
            _ => panic!("unexpected operation: {op}"),
        });
        (opened, closed)
    });
    let mut recovered = start();
    let mut ready = String::new();
    BufReader::new(recovered.0.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), format!("READY {port}"));
    assert_eq!(
        recovered.call(json!({"op":"health"}))["result"]["authorized"],
        true
    );
    assert_eq!(
        recovered.call(json!({"op":"stop"}))["result"]["stopped"],
        true
    );
    let exit = recovered.0.wait().unwrap().code();
    assert_eq!(exit, Some(0));
    drop(TcpStream::connect(addr).unwrap());
    assert_eq!(worker.join().unwrap(), (1, 1));
    clean();
    let receipt = dir.with_extension("port-conflict.json");
    fs::write(&receipt,serde_json::to_vec_pretty(&json!({"kit":dir.file_name().unwrap().to_str(),"loopback_port":port.port(),"conflict_exit":failure,"winsock_error":10048,"owner_reply":"owner","ready_on_failure":false,"hub_connections_on_failure":0,"recovery_same_address":true,"recovery_authorizations":1,"recovery_session_closes":1,"recovery_exit":exit,"package_files_after_failure_and_stop":files.len(),"memory_created":false})).unwrap()).unwrap();
    println!("port_conflict_receipt={}", receipt.display());
}
