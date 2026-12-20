//! Exact heap-allocation counter, latency probe, and output-equivalence suite
//! for `Scope::project` (Field Trials & Sokoban) across boundary and worst cases.
use g2a_companion_core::{agent::Agent, context::Scope, hub::Core, memory::Memory, Result};
use g2a_origin::jcs::{digest_sha256, parse_strict_json};
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::{Cell, RefCell},
    hint::black_box,
    path::PathBuf,
    rc::Rc,
    time::Instant,
};

struct CountingAlloc;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
    static BYTES: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while incrementing
// thread-local counters when tracking is enabled on the current thread.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            TRACKING.with(|on| {
                if on.get() {
                    ALLOCS.with(|c| c.set(c.get() + 1));
                    BYTES.with(|b| b.set(b.get() + layout.size()));
                }
            });
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let out = unsafe { System.realloc(ptr, layout, new_size) };
        if !out.is_null() {
            TRACKING.with(|on| {
                if on.get() {
                    ALLOCS.with(|c| c.set(c.get() + 1));
                    BYTES.with(|b| b.set(b.get() + new_size));
                }
            });
        }
        out
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn count_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOCS.with(|c| c.set(0));
    BYTES.with(|b| b.set(0));
    TRACKING.with(|on| on.set(true));
    let out = f();
    TRACKING.with(|on| on.set(false));
    let allocs = ALLOCS.with(Cell::get);
    let bytes = BYTES.with(Cell::get);
    (out, allocs, bytes)
}

fn median_ns<T>(iters: u128, mut run: impl FnMut() -> T) -> u128 {
    for _ in 0..32 {
        black_box(run());
    }
    let mut samples = [0u128; 9];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..iters {
            black_box(run());
        }
        *sample = start.elapsed().as_nanos() / iters;
    }
    samples.sort_unstable();
    samples[4]
}

#[derive(Clone)]
struct BenchHub(Rc<RefCell<(Value, Value)>>);

impl Core for BenchHub {
    fn call(&self, op: &str, _session: Option<&str>, _params: Value) -> Result<Value> {
        let d = self.0.borrow();
        match op {
            "session.authorize" => Ok(d.0.clone()),
            "session.heartbeat" => Ok(json!({
                "state": "active",
                "ready": true,
                "scope_digest": d.0["scope_digest"],
                "lease_deadline_ms": 4_102_444_800_000u64
            })),
            "context.pull" => Ok(d.1.clone()),
            _ => Err("unexpected_op"),
        }
    }

    fn confirmed(&self, _session: &str, _queue: &Value) -> Result<()> {
        Err("unexpected_confirm")
    }
}

fn seal_auth(
    slot: &str,
    method_id: &str,
    name: &str,
    arg_key: &str,
    schema_prop: Value,
) -> (Value, String) {
    let caps = json!([{
        "method_id": method_id,
        "name": name,
        "permitted_actors": ["player"],
        "default_policy": "confirm",
        "params_schema": {
            "type": "object",
            "required": [arg_key],
            "additionalProperties": false,
            "properties": { arg_key: schema_prop }
        }
    }]);
    let cap_digest =
        digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap()).unwrap();
    let frozen = json!({
        "core_id": "core-perf",
        "player_id": "p-perf",
        "game_instance_id": "g-perf",
        "slot_id": slot,
        "role_kind": "companion",
        "billing_mode": "player",
        "allow_chat": true,
        "allow_audio": false,
        "allow_visual": false,
        "capability_table_digest": cap_digest,
        "permitted_methods": { method_id: ["player"] }
    });
    let scope_digest = digest_sha256(
        "g2a.scope.v1",
        &parse_strict_json(&frozen.to_string()).unwrap(),
    )
    .unwrap();
    let auth = json!({
        "session_id": "sess-perf",
        "scope_digest": scope_digest,
        "capability_table_digest": cap_digest,
        "frozen_scope": frozen,
        "capability_table": caps
    });
    (auth, cap_digest)
}

fn trial_fixture(
    enum_size: usize,
    mask_choices: Vec<String>,
    status: &str,
    ready: bool,
) -> (Scope, Value, BenchHub) {
    let enum_vals: Vec<String> = (0..enum_size).map(|i| format!("选项{i}")).collect();
    let (auth, cap_digest) = seal_auth(
        "trial",
        "#40",
        "trial_action",
        "choice",
        json!({"type": "string", "minLength": 1, "maxLength": 64, "enum": enum_vals}),
    );
    let view = json!({
        "slot_id": "trial",
        "capability_table_digest": cap_digest,
        "epoch": 1,
        "rev": 3,
        "active_methods": [{
            "method_id": "#40",
            "actor": "player",
            "readiness": if ready { "ready" } else { "staged" },
            "targets": []
        }],
        "state_brief": {
            "trial": {
                "id": "01-01",
                "turn": 1,
                "remaining": 4,
                "status": status,
                "objective": "观察当前测试局面。",
                "state": {"进度": 1},
                "legal": mask_choices
            }
        }
    });
    let scope = Scope::authorized("trial", &auth).unwrap();
    let hub = BenchHub(Rc::new(RefCell::new((auth, view.clone()))));
    (scope, view, hub)
}

fn sokoban_fixture(rows: &[&str]) -> (Scope, Value, BenchHub) {
    let (auth, cap_digest) = seal_auth(
        "slot-sokoban",
        "#20",
        "sokoban_move",
        "direction",
        json!({"type": "string", "enum": ["up", "down", "left", "right"]}),
    );
    let view = json!({
        "slot_id": "slot-sokoban",
        "capability_table_digest": cap_digest,
        "epoch": 1,
        "rev": 2,
        "active_methods": [{
            "method_id": "#20",
            "actor": "player",
            "readiness": "ready",
            "targets": []
        }],
        "state_brief": {
            "sokoban": {
                "format": "sokoban/ascii-v1",
                "moves": 0,
                "won": false,
                "board": rows
            }
        }
    });
    let scope = Scope::authorized("slot-sokoban", &auth).unwrap();
    let hub = BenchHub(Rc::new(RefCell::new((auth, view.clone()))));
    (scope, view, hub)
}

#[test]
#[ignore = "manual paired release measurement"]
fn report_hotspots_allocations_and_latency() {
    println!("=== Field Trials Scope::project & ask_next ===");
    let trial_cases: Vec<(&str, usize, Vec<String>, &str, bool, u128)> = vec![
        ("empty_0", 8, vec![], "playing", true, 5000),
        (
            "typical_2",
            2,
            (0..2).map(|i| format!("选项{i}")).collect(),
            "playing",
            true,
            4000,
        ),
        (
            "medium_16",
            16,
            (0..16).map(|i| format!("选项{i}")).collect(),
            "playing",
            true,
            1500,
        ),
        (
            "worst_accepted_128",
            128,
            (0..128).map(|i| format!("选项{i}")).collect(),
            "playing",
            true,
            300,
        ),
        (
            "worst_rejected_128",
            128,
            (0..128).map(|i| format!("未授权{i}")).collect(),
            "playing",
            true,
            500,
        ),
        (
            "boundary_terminal_128",
            128,
            (0..128).map(|i| format!("选项{i}")).collect(),
            "won",
            true,
            1000,
        ),
    ];

    for (name, enum_n, mask, status, ready, iters) in trial_cases {
        let (scope, view, hub) = trial_fixture(enum_n, mask, status, ready);
        let (frame, proj_allocs, proj_bytes) =
            count_allocs(|| scope.project(black_box(&view)).unwrap());
        let proj_ns = median_ns(iters, || scope.project(black_box(&view)).unwrap());

        let db = PathBuf::from(format!(
            "target/perf-unused-{}.sqlite",
            g2a_companion_core::id().unwrap()
        ));
        let mut agent =
            Agent::new(hub, "trial".into(), Memory(db), None).local_policy(false, false);
        agent.command(&json!({"op": "open"})).unwrap();
        let ask = json!({"op": "ask_next"});
        let _warm = agent.command(&ask).unwrap();
        let (_, ask_allocs, ask_bytes) = count_allocs(|| agent.command(black_box(&ask)).unwrap());
        let ask_ns = median_ns(iters, || agent.command(black_box(&ask)).unwrap());

        println!(
            "trial/{name}: legal_out={} | project: allocs={proj_allocs} bytes={proj_bytes} median_ns={proj_ns} | ask_next: allocs={ask_allocs} bytes={ask_bytes} median_ns={ask_ns}",
            frame.legal.len()
        );
    }

    println!("=== Sokoban Scope::project (including Board::search) ===");
    let sokoban_cases: [(&str, &[&str], u128); 6] = [
        ("corner_deadlock", &["######", "#$ @.#", "######"], 5000),
        ("one_step_win", &["######", "# @$.#", "######"], 5000),
        (
            "two_box_route",
            &["#######", "# . . #", "# $ $ #", "#  @  #", "#######"],
            500,
        ),
        (
            "unreachable_closed",
            &["#########", "# @ $ #.#", "#   $ #.#", "#########"],
            5000,
        ),
        (
            "five_box_dead_corridor",
            &[
                "#################",
                "#               #",
                "#     $$$$$     #",
                "##### ..+.. #####",
                "#################",
            ],
            200,
        ),
        (
            "worst_budget_8192",
            &[
                "###########",
                "#   ...   #",
                "#  $$$$$  #",
                "#    @    #",
                "#   $     #",
                "#   ...   #",
                "###########",
            ],
            25,
        ),
    ];

    for (name, rows, iters) in sokoban_cases {
        let (scope, view, _hub) = sokoban_fixture(rows);
        let (frame, allocs, bytes) = count_allocs(|| scope.project(black_box(&view)).unwrap());
        let ns = median_ns(iters, || scope.project(black_box(&view)).unwrap());
        println!(
            "sokoban/{name}: legal={:?} reason={:?} | project: allocs={allocs} bytes={bytes} median_ns={ns}",
            frame.legal, frame.reason
        );
    }

    println!("=== Short-Plan / Multi-Table Planner via Agent::ask_next ===");
    let plan_cases: Vec<(&str, Value, Vec<&str>, i64, u128)> = vec![
        (
            "one_step_spare",
            json!({
                "id": "p-1",
                "turn": 1,
                "remaining": 4,
                "status": "playing",
                "objective": "多表目标：产=2至3，温=0至2，电=0至2。按键效果：快制（产+2，温+1，电-1）；稳制（产+1，温+0，电-1）；散热（产+0，温-1，电+0）。按键前提：快制（电=1至3，温=0至1）；稳制（电=1至3）。按后依次触发：温=2至9时（产+0，温-1，电+0）。拍末限制：第2拍温=0至2。读数不得为负。",
                "state": {"产": 0, "温": 0, "电": 2}
            }),
            vec!["稳制", "散热", "快制"],
            4,
            2000,
        ),
        (
            "conditional_6step",
            json!({
                "id": "p-6",
                "turn": 0,
                "remaining": 7,
                "status": "playing",
                "objective": "多表目标：产=5，温=0至2，电=0至3，压=0至2。按键效果：快制（产+2，温+2，电-1，压+1）；稳制（产+1，温+0，电-1，压+0）；散热（产+0，温-2，电+0，压-1）；充能（产+0，温+1，电+2，压+0）。按键前提：快制（电=1至3，温=0至1）；稳制（电=1至3）。按后依次触发：温=3至9时（产-1，温-1，电+0，压+1）；压=2至9时（产+0，温+0，电+0，压-1）。拍末限制：第1至3拍温=0至2；第4至6拍压=0至1。读数不得为负。",
                "state": {"产": 0, "温": 0, "电": 1, "压": 0}
            }),
            vec!["充能", "散热", "稳制", "快制"],
            7,
            400,
        ),
        (
            "additive_9step",
            json!({
                "id": "p-rack",
                "turn": 0,
                "remaining": 9,
                "status": "playing",
                "objective": "多表目标：甲=118，乙=117，丙=101，丁=101。按键效果：甲微（甲+1，乙+0，丙+0，丁+0）；甲快（甲+8，乙+0，丙+0，丁+0）；乙微（甲+0，乙+1，丙+0，丁+0）；乙快（甲+0，乙+8，丙+0，丁+0）；丙微（甲+0，乙+0，丙+1，丁+0）；丙快（甲+0，乙+0，丙+8，丁+0）；丁微（甲+0，乙+0，丙+0，丁+1）；丁快（甲+0，乙+0，丙+0，丁+8）。读数不得为负。",
                "state": {"甲": 100, "乙": 100, "丙": 100, "丁": 100}
            }),
            vec![
                "甲微", "甲快", "乙微", "乙快", "丙微", "丙快", "丁微", "丁快",
            ],
            9,
            100,
        ),
        (
            "additive_12step_unsolvable",
            json!({
                "id": "p-rain",
                "turn": 0,
                "remaining": 12,
                "status": "playing",
                "objective": "多表目标：甲=111，乙=110，丙=108，丁=106。按键效果：键一（甲+2，乙+0，丙+0，丁+0）；键二（甲+4，乙+2，丙+0，丁+0）；键三（甲+0，乙+2，丙+2，丁+0）；键四（甲+0，乙+4，丙+0，丁+2）；键五（甲+0，乙+0，丙+4，丁+0）；键六（甲+0，乙+0，丙+2，丁+4）；键七（甲+2，乙+2，丙+2，丁+2）；键八（甲+0，乙+0，丙+0，丁+2）。读数不得为负。",
                "state": {"甲": 100, "乙": 100, "丙": 100, "丁": 100}
            }),
            vec![
                "键一", "键二", "键三", "键四", "键五", "键六", "键七", "键八",
            ],
            12,
            60,
        ),
        (
            "additive_12step_coupled_unsolvable",
            json!({
                "id": "p-coupled",
                "turn": 0,
                "remaining": 12,
                "status": "playing",
                "objective": "多表目标：甲=114，乙=114，丙=114，丁=114。按键效果：甲微（甲+1，乙+0，丙+0，丁+0）；甲快（甲+5，乙+0，丙+0，丁+0）；乙微（甲+0，乙+1，丙+0，丁+0）；乙快（甲+0，乙+5，丙+0，丁+0）；丙微（甲+0，乙+0，丙+1，丁+0）；丙快（甲+0，乙+0，丙+5，丁+0）；丁微（甲+0，乙+0，丙+0，丁+1）；丁快（甲+0，乙+0，丙+0，丁+5）。读数不得为负。",
                "state": {"甲": 100, "乙": 100, "丙": 100, "丁": 100}
            }),
            vec![
                "甲微", "甲快", "乙微", "乙快", "丙微", "丙快", "丁微", "丁快",
            ],
            12,
            60,
        ),
        (
            "ordered_4096_limit",
            json!({
                "id": "p-bfs4096",
                "turn": 0,
                "remaining": 12,
                "status": "playing",
                "objective": "多表目标：甲=99，乙=99，丙=99，丁=99。按键效果：键一（甲+1，乙+0，丙+0，丁+0）；键二（甲+0，乙+1，丙+0，丁+0）；键三（甲+0，乙+0，丙+1，丁+0）；键四（甲+0，乙+0，丙+0，丁+1）；键五（甲+2，乙+1，丙+0，丁+0）；键六（甲+0，乙+2，丙+1，丁+0）。按后依次触发：甲=50至60时（甲+0，乙+0，丙+0，丁+0）。读数不得为负。",
                "state": {"甲": 0, "乙": 0, "丙": 0, "丁": 0}
            }),
            vec!["键一", "键二", "键三", "键四", "键五", "键六"],
            12,
            300,
        ),
        (
            "conditional_4096_expand",
            json!({
                "id": "p-cond4096",
                "turn": 0,
                "remaining": 12,
                "status": "playing",
                "objective": "多表目标：甲=11，乙=0，丙=0，丁=0。按键效果：键一（甲+1，乙+0，丙+0，丁+0）；键二（甲+0，乙+1，丙+0，丁+0）；键三（甲+0，乙+0，丙+1，丁+0）；键四（甲+0，乙+0，丙+0，丁+1）；键五（甲+1，乙+1，丙+0，丁+0）；键六（甲+0，乙+1，丙+1，丁+0）。按键前提：键一（甲=0至9）；键五（甲=0至9）。读数不得为负。",
                "state": {"甲": 0, "乙": 0, "丙": 0, "丁": 0}
            }),
            vec!["键一", "键二", "键三", "键四", "键五", "键六"],
            12,
            30,
        ),
    ];

    for (name, mut trial_body, buttons, _rem, iters) in plan_cases {
        let btn_strings: Vec<String> = buttons.iter().map(|s| (*s).to_owned()).collect();
        trial_body["legal"] = json!(btn_strings);
        let (auth, cap_digest) = seal_auth(
            "trial",
            "#40",
            "trial_action",
            "choice",
            json!({"type": "string", "enum": btn_strings}),
        );
        let view = json!({
            "slot_id": "trial",
            "capability_table_digest": cap_digest,
            "epoch": 1,
            "rev": 2,
            "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
            "state_brief": { "trial": trial_body }
        });
        let hub = BenchHub(Rc::new(RefCell::new((auth, view))));
        let db = PathBuf::from("target/perf-plan-unused.sqlite");
        let mut agent =
            Agent::new(hub, "trial".into(), Memory(db), None).local_policy(false, false);
        agent.command(&json!({"op": "open"})).unwrap();
        let ask = json!({"op": "ask_next"});
        let _warm = agent.command(&ask).unwrap();
        let (reply, allocs, bytes) = count_allocs(|| agent.command(black_box(&ask)).unwrap());
        let ns = median_ns(iters, || agent.command(black_box(&ask)).unwrap());
        println!(
            "plan/{name}: choice={} | ask_next: allocs={allocs} bytes={bytes} median_ns={ns}",
            reply["choice"]
        );
    }

    println!("=== Live Hall Step-History & Estimate via Agent::ask_next ===");
    // 1) Conditional 4-gauge risk-aware replanning with live `player_step` history:
    {
        let btns: Vec<String> = ["快制", "稳制", "散热", "充能"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (auth, cap_digest) = seal_auth(
            "trial",
            "#40",
            "trial_action",
            "choice",
            json!({"type": "string", "enum": btns}),
        );
        let obj = "多表目标：产=7至8，温=0至8，电=0至5，压=0至4。按键效果：快制（产+2，温+1，电-1，压+0）；稳制（产+1，温+0，电-1，压+0）；散热（产+0，温-2，电+0，压+0）；充能（产+0，温+0，电+2，压+0）。按键前提：快制（电=1至8，温=0至6）；稳制（电=1至8）。读数不得为负。";
        let mk_view = |rev: u64, turn: u64, rem: u64, p: i64, t: i64, e: i64, ch: Option<&str>| {
            json!({
                "slot_id": "trial",
                "capability_table_digest": cap_digest,
                "epoch": 1,
                "rev": rev,
                "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                "state_brief": {
                    "trial": {
                        "id": "00-21",
                        "turn": turn,
                        "remaining": rem,
                        "status": "playing",
                        "objective": obj,
                        "state": {"产": p, "温": t, "电": e, "压": 0},
                        "legal": btns,
                        "player_step": {"turn": turn, "choice": ch}
                    }
                }
            })
        };
        let hub = BenchHub(Rc::new(RefCell::new((
            auth,
            mk_view(1, 0, 8, 0, 0, 6, None),
        ))));
        let mut agent = Agent::new(
            hub.clone(),
            "trial".into(),
            Memory(PathBuf::from("target/perf-hall-res-unused.sqlite")),
            None,
        )
        .local_policy(false, false);
        agent.command(&json!({"op": "open"})).unwrap();
        agent.command(&json!({"op": "observe"})).unwrap();
        // 3 consecutive presses of 快制 with +1 extra heat residual each beat (温: 0 -> 2 -> 4 -> 6)
        for (rev, turn, rem, p, t) in [(2, 1, 7, 2, 2), (3, 2, 6, 4, 4), (4, 3, 5, 6, 6)] {
            hub.0.borrow_mut().1 = mk_view(rev, turn, rem, p, t, 6 - turn as i64, Some("快制"));
            agent.command(&json!({"op": "observe"})).unwrap();
        }
        let ask = json!({"op": "ask_next"});
        let _warm = agent.command(&ask).unwrap();
        let (rep_settled, a_set, b_set) = count_allocs(|| agent.command(black_box(&ask)).unwrap());
        let ns_set = median_ns(400, || agent.command(black_box(&ask)).unwrap());
        println!(
            "hall/live_residual_settled_ask: choice={} | ask_next: allocs={a_set} bytes={b_set} median_ns={ns_set}",
            rep_settled["choice"]
        );
        // Also measure ask_next arriving *before* observe on turn 4:
        hub.0.borrow_mut().1 = mk_view(5, 4, 4, 7, 6, 2, Some("稳制"));
        let (rep_fresh, a_fr, b_fr) = count_allocs(|| agent.command(black_box(&ask)).unwrap());
        let ns_fr = median_ns(400, || agent.command(black_box(&ask)).unwrap());
        println!(
            "hall/live_residual_fresh_ask: choice={} | ask_next: allocs={a_fr} bytes={b_fr} median_ns={ns_fr}",
            rep_fresh["choice"]
        );
    }

    // 2) Counterfactual multi-route Estimate + sensitivity ranking (`03-07` style):
    {
        let btns: Vec<String> = ["蓄力", "微调", "起跳"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (auth, cap_digest) = seal_auth(
            "trial",
            "#40",
            "trial_action",
            "choice",
            json!({"type": "string", "enum": btns}),
        );
        let obj = "起跳时蓄力决定落点，三至四为平台，落空结束。";
        let mk_est = |rev: u64, turn: u64, rem: u64, force: i64, ch: Option<&str>| {
            json!({
                "slot_id": "trial",
                "capability_table_digest": cap_digest,
                "epoch": 1,
                "rev": rev,
                "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                "state_brief": {
                    "trial": {
                        "id": "03-07",
                        "turn": turn,
                        "remaining": rem,
                        "status": "playing",
                        "objective": obj,
                        "state": {"力": force, "落点": 0, "腾空": 0, "落空": 0},
                        "legal": btns,
                        "player_step": {"turn": turn, "choice": ch}
                    }
                }
            })
        };
        let hub = BenchHub(Rc::new(RefCell::new((auth, mk_est(1, 0, 11, 15, None)))));
        let mut agent = Agent::new(
            hub.clone(),
            "trial".into(),
            Memory(PathBuf::from("target/perf-hall-est-unused.sqlite")),
            None,
        )
        .local_policy(false, false);
        agent.command(&json!({"op": "open"})).unwrap();
        agent.command(&json!({"op": "observe"})).unwrap();
        // 2x 蓄力 (-2 each: 15 -> 13 -> 11), 3x 微调 (-1 each: 11 -> 10 -> 9 -> 8), 6 turns left -> route-room!
        for (rev, turn, rem, f_val, ch) in [
            (2, 1, 10, 13, "蓄力"),
            (3, 2, 9, 11, "蓄力"),
            (4, 3, 8, 10, "微调"),
            (5, 4, 7, 9, "微调"),
            (6, 5, 6, 8, "微调"),
        ] {
            hub.0.borrow_mut().1 = mk_est(rev, turn, rem, f_val, Some(ch));
            agent.command(&json!({"op": "observe"})).unwrap();
        }
        let ask = json!({"op": "ask_next"});
        let _warm = agent.command(&ask).unwrap();
        let (rep_est, a_est, b_est) = count_allocs(|| agent.command(black_box(&ask)).unwrap());
        let ns_est = median_ns(400, || agent.command(black_box(&ask)).unwrap());
        assert!(
            rep_est["observed_change"]
                .as_str()
                .unwrap()
                .contains("微调"),
            "unexpected estimate: {rep_est}"
        );
        println!("hall/live_estimate_ask: allocs={a_est} bytes={b_est} median_ns={ns_est}");
    }

    // 3) Resident `observe` with 4-gauge, 4-button `visible_effects` (`gauge_caps_v1`) + ticket minting:
    {
        let btns: Vec<String> = ["供能", "冷却", "加压", "稳流"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (auth, cap_digest) = seal_auth(
            "trial",
            "#40",
            "trial_action",
            "choice",
            json!({"type": "string", "enum": btns}),
        );
        let mk_caps_view = |rev: u64, turn: u64, ch_flip: bool| {
            let order = if ch_flip {
                vec!["冷却", "供能", "加压", "稳流"]
            } else {
                vec!["供能", "冷却", "加压", "稳流"]
            };
            let mut changes = Vec::with_capacity(24);
            for &b in &["供能", "冷却", "加压", "稳流"] {
                for &(g, d_act, d_end) in
                    &[("温", 1, -1), ("压", 1, 0), ("流", 2, -1), ("电", -1, 1)]
                {
                    changes
                        .push(json!({"choice": b, "gauge": g, "phase": "action", "delta": d_act}));
                    if g == "温" || g == "流" {
                        changes
                            .push(json!({"choice": b, "gauge": g, "phase": "end", "delta": d_end}));
                    }
                }
            }
            json!({
                "slot_id": "trial",
                "capability_table_digest": cap_digest,
                "epoch": 1,
                "rev": rev,
                "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                "state_brief": {
                    "trial": {
                        "id": "04-02",
                        "turn": turn,
                        "remaining": 8,
                        "status": "playing",
                        "objective": "保持各项读数在安全上限内推进。",
                        "state": {"温": 3, "压": 2, "流": 4, "电": 5},
                        "legal": order,
                        "visible_effects": {
                            "kind": "gauge_caps_v1",
                            "for_turn": turn,
                            "checks": [
                                {"gauge": "温", "start": 3, "max": 6, "phase": "end"},
                                {"gauge": "压", "start": 2, "max": 5, "phase": "action"},
                                {"gauge": "流", "start": 4, "max": 8, "phase": "end"},
                                {"gauge": "电", "start": 5, "max": 9, "phase": "action"}
                            ],
                            "changes": changes
                        }
                    }
                }
            })
        };
        let v_a = mk_caps_view(2, 1, false);
        let hub = BenchHub(Rc::new(RefCell::new((auth, mk_caps_view(1, 0, false)))));
        let mut agent = Agent::new(
            hub.clone(),
            "trial".into(),
            Memory(PathBuf::from("target/perf-caps-unused.sqlite")),
            None,
        )
        .local_policy(false, false);
        agent.command(&json!({"op": "open"})).unwrap();
        let obs = json!({"op": "observe"});
        agent.command(&obs).unwrap();
        hub.0.borrow_mut().1 = v_a;
        let (rep_caps, a_caps, b_caps) = count_allocs(|| agent.command(black_box(&obs)).unwrap());
        assert!(
            rep_caps["suggestion"]["ticket"].is_string(),
            "expected minted ticket: {rep_caps}"
        );
        let mut step_rev = 3u64;
        let mut step_turn = 2u64;
        let ns_caps = median_ns(300, || {
            {
                let mut guard = hub.0.borrow_mut();
                guard.1["rev"] = Value::from(step_rev);
                let tr = &mut guard.1["state_brief"]["trial"];
                tr["turn"] = Value::from(step_turn);
                tr["visible_effects"]["for_turn"] = Value::from(step_turn);
                if let Some(arr) = tr["legal"].as_array_mut() {
                    arr.swap(0, 1);
                }
            }
            step_rev += 1;
            step_turn += 1;
            agent.command(black_box(&obs)).unwrap()
        });
        println!(
            "trial/visible_effects_observe: choice={} | observe: allocs={a_caps} bytes={b_caps} median_ns={ns_caps}",
            rep_caps["suggestion"]["choice"]
        );
    }

    println!("=== Provider SQLite Multi-Timeline Recall ===");
    {
        use g2a_companion_core::provider::store::ProviderStore;
        let store = ProviderStore::open(":memory:").unwrap();
        let tags = ["main", "side", "archive", ""];
        for i in 0..384u64 {
            let ep = (i % 4) + 1;
            let tag = tags[(i as usize) % tags.len()];
            let kind = if i % 9 == 0 { "episodic" } else { "passive" };
            store
                .append_memory_for_epoch_and_timeline(
                    "ns-bench",
                    "tenant-a",
                    "player-1",
                    "slot-rpg",
                    ep,
                    tag,
                    kind,
                    &format!(r#"{{"rev":{i},"seen":{{"gate":"琥珀舱门-{i}","status":"locked"}}}}"#),
                )
                .unwrap();
        }
        let allowed = vec!["main".to_owned()];
        let _warm = store.recall_for_epoch_and_timelines("ns-bench", 2, &allowed, 16);
        let (recalled, a_sql, b_sql) = count_allocs(|| {
            store.recall_for_epoch_and_timelines(black_box("ns-bench"), 2, black_box(&allowed), 16)
        });
        assert_eq!(recalled.len(), 16);
        let ns_sql = median_ns(400, || {
            store.recall_for_epoch_and_timelines(black_box("ns-bench"), 2, black_box(&allowed), 16)
        });
        println!(
            "provider/sqlite_recall_384: out={} | allocs={a_sql} bytes={b_sql} median_ns={ns_sql}",
            recalled.len()
        );
    }
}

#[test]
fn choice_rule_and_projection_agree_with_reference_validator_and_zero_temp_allocs() {
    use g2a_origin::{jcs::JsonObject, validate_args_against_schema};

    let sample_choices: Vec<String> = vec![
        "a".into(),
        "ab".into(),
        "abc".into(),
        "abcd".into(),
        "abcde".into(),
        "abcdef".into(),
        "abcdefg".into(),
        "选项0".into(),
        "选项1".into(),
        "选项7".into(),
        "选项8".into(),
        "选项15".into(),
        "选项63".into(),
        "选项127".into(),
        "选项128".into(),
        "未授权0".into(),
        "开滩".into(),
        "固堤".into(),
        "收盐".into(),
        "备电".into(),
        "等待".into(),
        "换电".into(),
        r#"取"样\本🚀"#.into(),
        "中".repeat(63),
        "x".repeat(64),
    ];

    let small_enum = json!(["a", "选项0", r#"取"样\本🚀"#]);
    let large_enum: Vec<String> = (0..128).map(|i| format!("选项{i}")).collect();
    let mixed_enum = json!([42, null, "选项0", "ab", "选项0"]);

    let prop_specs = vec![
        Value::Null,
        json!(true),
        json!({}),
        json!({"type": 123}),
        json!({"type": "custom"}),
        json!({"type": "integer"}),
        json!({"type": "boolean"}),
        json!({"type": "number"}),
        json!({"type": "array"}),
        json!({"type": "object"}),
        json!({"type": "string"}),
        json!({"type": "string", "minLength": 2, "maxLength": 6}),
        json!({"type": "string", "minLength": 3.0, "maxLength": 64}),
        json!({"type": "string", "minLength": 5, "maxLength": 2}),
        json!({"type": "string", "maxLength": -1}),
        json!({"type": "string", "enum": []}),
        json!({"type": "string", "enum": [42, false]}),
        json!({"type": "string", "enum": small_enum}),
        json!({"type": "string", "minLength": 3, "enum": small_enum}),
        json!({"type": "string", "enum": mixed_enum}),
        json!({"type": "string", "minLength": 3, "maxLength": 6, "enum": large_enum}),
    ];

    let req_variants = [
        None,
        Some(json!([])),
        Some(json!(["choice"])),
        Some(json!(["other"])),
        Some(json!([123, "choice"])),
    ];
    let addl_variants = [None, Some(json!(true)), Some(json!(false))];
    let prop_modes = ["choice", "other_only", "missing", "non_object"];

    let mut checked_cases = 0usize;
    for req in &req_variants {
        for addl in &addl_variants {
            for mode in prop_modes {
                for spec in &prop_specs {
                    if mode != "choice" && !spec.is_null() {
                        continue;
                    }
                    let mut schema = serde_json::Map::new();
                    schema.insert("type".into(), json!("object"));
                    if let Some(r) = req {
                        schema.insert("required".into(), r.clone());
                    }
                    if let Some(a) = addl {
                        schema.insert("additionalProperties".into(), a.clone());
                    }
                    match mode {
                        "choice" => {
                            let mut p = serde_json::Map::new();
                            if !spec.is_null() {
                                p.insert("choice".into(), spec.clone());
                            }
                            schema.insert("properties".into(), Value::Object(p));
                        }
                        "other_only" => {
                            schema
                                .insert("properties".into(), json!({"other": {"type": "string"}}));
                        }
                        "non_object" => {
                            schema.insert("properties".into(), json!("not_an_object"));
                        }
                        _ => {}
                    }
                    let schema_val = Value::Object(schema);
                    let sdk_schema = parse_strict_json(&schema_val.to_string())
                        .unwrap()
                        .as_object()
                        .unwrap()
                        .clone();

                    // Build authorized Scope with this exact params_schema.
                    let caps = json!([{
                        "method_id": "#40",
                        "name": "trial_action",
                        "permitted_actors": ["player"],
                        "default_policy": "confirm",
                        "params_schema": schema_val
                    }]);
                    let cap_digest =
                        digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap())
                            .unwrap();
                    let frozen = json!({
                        "core_id": "c",
                        "player_id": "p",
                        "game_instance_id": "g",
                        "slot_id": "trial",
                        "role_kind": "companion",
                        "billing_mode": "player",
                        "allow_chat": true,
                        "allow_audio": false,
                        "allow_visual": false,
                        "capability_table_digest": cap_digest,
                        "permitted_methods": { "#40": ["player"] }
                    });
                    let scope_digest = digest_sha256(
                        "g2a.scope.v1",
                        &parse_strict_json(&frozen.to_string()).unwrap(),
                    )
                    .unwrap();
                    let auth = json!({
                        "session_id": "s",
                        "scope_digest": scope_digest,
                        "capability_table_digest": cap_digest,
                        "frozen_scope": frozen,
                        "capability_table": caps
                    });
                    let scope = Scope::authorized("trial", &auth).unwrap();

                    // Reference expected legal list via g2a_origin::validate_args_against_schema
                    let mut mask_with_dups = sample_choices.clone();
                    mask_with_dups.push("选项0".into());
                    let mut expected_active = Vec::new();
                    for c in &mask_with_dups {
                        let args = JsonObject::from([("choice".to_owned(), c.as_str().into())]);
                        if validate_args_against_schema(&args, &sdk_schema).is_ok()
                            && !expected_active.iter().any(|v| v == c)
                        {
                            expected_active.push(c.clone());
                        }
                    }

                    for (status, ready) in [("playing", true), ("playing", false), ("won", true)] {
                        let view = json!({
                            "slot_id": "trial",
                            "capability_table_digest": cap_digest,
                            "epoch": 1,
                            "rev": 1,
                            "active_methods": [{
                                "method_id": "#40",
                                "actor": "player",
                                "readiness": if ready { "ready" } else { "staged" },
                                "targets": []
                            }],
                            "state_brief": {
                                "trial": {
                                    "turn": 2,
                                    "status": status,
                                    "legal": mask_with_dups
                                }
                            }
                        });
                        let actual = scope.project(&view).unwrap();
                        let expected: &[String] = if ready && status == "playing" {
                            &expected_active
                        } else {
                            &[]
                        };
                        assert_eq!(actual.legal, expected);
                        checked_cases += mask_with_dups.len();
                    }
                }
            }
        }
    }
    assert!(checked_cases > 20_000, "checked_cases={checked_cases}");

    // Verify exact post-optimization heap allocation invariants on boundary & worst cases.
    let (scope0, view0, _) = trial_fixture(8, vec![], "playing", true);
    assert_eq!(count_allocs(|| scope0.project(&view0).unwrap()).1, 0);

    let (scope2, view2, _) =
        trial_fixture(2, vec!["选项0".into(), "选项1".into()], "playing", true);
    assert_eq!(count_allocs(|| scope2.project(&view2).unwrap()).1, 3); // 1 Vec + 2 Strings

    let (scope128, view128, _) = trial_fixture(
        128,
        (0..128).map(|i| format!("选项{i}")).collect(),
        "playing",
        true,
    );
    assert_eq!(count_allocs(|| scope128.project(&view128).unwrap()).1, 129); // 1 Vec + 128 Strings

    let (scope_rej, view_rej, _) = trial_fixture(
        128,
        (0..128).map(|i| format!("未授权{i}")).collect(),
        "playing",
        true,
    );
    assert_eq!(count_allocs(|| scope_rej.project(&view_rej).unwrap()).1, 0);

    let (scope_won, view_won, _) = trial_fixture(
        128,
        (0..128).map(|i| format!("选项{i}")).collect(),
        "won",
        true,
    );
    assert_eq!(count_allocs(|| scope_won.project(&view_won).unwrap()).1, 0);

    // 128-entry menu with interleaved duplicates exercises the 256-slot stack dedup path.
    let mut dup128 = Vec::with_capacity(128);
    for i in 0..128 {
        dup128.push(format!("选项{}", i % 64));
    }
    let (scope_dup, view_dup, _) = trial_fixture(128, dup128, "playing", true);
    let (frame_dup, allocs_dup, _) = count_allocs(|| scope_dup.project(&view_dup).unwrap());
    let expected_dup: Vec<String> = (0..64).map(|i| format!("选项{i}")).collect();
    assert_eq!(frame_dup.legal, expected_dup);
    assert_eq!(allocs_dup, 65); // 1 Vec + 64 unique Strings, 0 temporary allocs
}

#[test]
fn multi_table_packed_planner_matches_independent_simulation_and_reduces_allocs() {
    // 1. Independent tree simulation for conditional 3-gauge multi-table boards
    //    (guards + ordered events + turn windows, across 1..=4 remaining turns).
    let names = ["快制", "稳制", "散热"];
    let simulate = |mut p: i64, mut t: i64, mut e: i64, seq: &[usize], target_p: i64| -> bool {
        for (idx, &btn) in seq.iter().enumerate() {
            let turn_after = 2 + idx as i64;
            match btn {
                0 if (1..=3).contains(&e) && (0..=1).contains(&t) => {
                    p += 2;
                    t += 1;
                    e -= 1;
                }
                1 if (1..=3).contains(&e) => {
                    p += 1;
                    e -= 1;
                }
                2 => {
                    t -= 1;
                }
                _ => return false,
            }
            if !(0..=999).contains(&p) || !(0..=999).contains(&t) || !(0..=999).contains(&e) {
                return false;
            }
            if (2..=9).contains(&t) {
                t -= 1;
            }
            if turn_after == 2 && !(0..=2).contains(&t) {
                return false;
            }
            if (target_p..=target_p + 1).contains(&p)
                && (0..=2).contains(&t)
                && (0..=2).contains(&e)
            {
                return idx + 1 == seq.len();
            }
        }
        false
    };

    let ref_first =
        |p0: i64, t0: i64, e0: i64, target_p: i64, rem: usize, mask: u8| -> Option<&'static str> {
            if (target_p..=target_p + 1).contains(&p0)
                && (0..=2).contains(&t0)
                && (0..=2).contains(&e0)
            {
                return None;
            }
            for len in 1..=rem {
                let total = 3usize.pow(len as u32);
                for code in 0..total {
                    let mut seq = [0usize; 4];
                    let mut tmp = code;
                    for s in (0..len).rev() {
                        seq[s] = tmp % 3;
                        tmp /= 3;
                    }
                    if mask & (1 << seq[0]) == 0 {
                        continue;
                    }
                    // All buttons in mask must also be permitted on subsequent turns.
                    if seq[..len].iter().any(|&b| mask & (1 << b) == 0) {
                        continue;
                    }
                    if simulate(p0, t0, e0, &seq[..len], target_p) {
                        return Some(names[seq[0]]);
                    }
                }
            }
            None
        };

    let mut checked = 0usize;
    for target_p in [2, 3, 4] {
        let brief = format!(
            "多表目标：产={target_p}至{}，温=0至2，电=0至2。按键效果：快制（产+2，温+1，电-1）；稳制（产+1，温+0，电-1）；散热（产+0，温-1，电+0）。按键前提：快制（电=1至3，温=0至1）；稳制（电=1至3）。按后依次触发：温=2至9时（产+0，温-1，电+0）。拍末限制：第2拍温=0至2。读数不得为负。",
            target_p + 1
        );
        for p0 in [0, 1] {
            for t0 in [0, 1, 2] {
                for e0 in [1, 2, 3] {
                    for mask in 1u8..8 {
                        let legal: Vec<String> = (0..3)
                            .filter(|i| mask & (1 << i) != 0)
                            .map(|i| names[i].to_owned())
                            .collect();
                        let (auth, cap_digest) = seal_auth(
                            "trial",
                            "#40",
                            "trial_action",
                            "choice",
                            json!({"type": "string", "enum": legal}),
                        );
                        for rem in 1..=4 {
                            let view = json!({
                                "slot_id": "trial",
                                "capability_table_digest": cap_digest,
                                "epoch": 1,
                                "rev": 2,
                                "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                                "state_brief": {
                                    "trial": {
                                        "id": "sim",
                                        "turn": 1,
                                        "remaining": rem,
                                        "status": "playing",
                                        "objective": brief,
                                        "state": {"产": p0, "温": t0, "电": e0},
                                        "legal": legal
                                    }
                                }
                            });
                            let hub = BenchHub(Rc::new(RefCell::new((auth.clone(), view))));
                            let mut agent = Agent::new(
                                hub,
                                "trial".into(),
                                Memory(PathBuf::from("target/perf-sim-unused.sqlite")),
                                None,
                            )
                            .local_policy(false, false);
                            agent.command(&json!({"op": "open"})).unwrap();
                            let ask = agent.command(&json!({"op": "ask_next"})).unwrap();
                            let expected = ref_first(p0, t0, e0, target_p, rem, mask);
                            assert_eq!(
                                ask["choice"].as_str(),
                                expected,
                                "target_p={target_p} start=({p0},{t0},{e0}) mask={mask} rem={rem}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 1512);

    // 2. Verify memory reduction on 12-step unsolvable additive & 4096-state ordered BFS.
    let rain_btns: Vec<String> = [
        "键一", "键二", "键三", "键四", "键五", "键六", "键七", "键八",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let (auth_rain, cap_rain) = seal_auth(
        "trial",
        "#40",
        "trial_action",
        "choice",
        json!({"type": "string", "enum": rain_btns}),
    );
    let view_rain = json!({
        "slot_id": "trial",
        "capability_table_digest": cap_rain,
        "epoch": 1,
        "rev": 2,
        "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
        "state_brief": {
            "trial": {
                "id": "p-rain",
                "turn": 0,
                "remaining": 12,
                "status": "playing",
                "objective": "多表目标：甲=111，乙=110，丙=108，丁=106。按键效果：键一（甲+2，乙+0，丙+0，丁+0）；键二（甲+4，乙+2，丙+0，丁+0）；键三（甲+0，乙+2，丙+2，丁+0）；键四（甲+0，乙+4，丙+0，丁+2）；键五（甲+0，乙+0，丙+4，丁+0）；键六（甲+0，乙+0，丙+2，丁+4）；键七（甲+2，乙+2，丙+2，丁+2）；键八（甲+0，乙+0，丙+0，丁+2）。读数不得为负。",
                "state": {"甲": 100, "乙": 100, "丙": 100, "丁": 100},
                "legal": rain_btns
            }
        }
    });
    let hub_rain = BenchHub(Rc::new(RefCell::new((auth_rain, view_rain))));
    let mut agent_rain = Agent::new(
        hub_rain,
        "trial".into(),
        Memory(PathBuf::from("target/perf-rain-unused.sqlite")),
        None,
    )
    .local_policy(false, false);
    agent_rain.command(&json!({"op": "open"})).unwrap();
    let ask_cmd = json!({"op": "ask_next"});
    let _ = agent_rain.command(&ask_cmd).unwrap();
    let (ans_rain, rain_allocs, rain_bytes) =
        count_allocs(|| agent_rain.command(&ask_cmd).unwrap());
    assert!(ans_rain["choice"].is_null());
    assert!(
        rain_bytes < 80_000,
        "expected compact additive table < 80 KB, got {rain_bytes} B ({rain_allocs} allocs)"
    );

    // 3. Exhaustive independent simulation for mixed Add + Assign (`表=N`) actions & reset events.
    let assign_names = ["换瓶", "下潜", "完成"];
    let sim_assign = |mut d: i64, mut o: i64, mut f: i64, seq: &[usize], cap_o: i64| -> bool {
        for (idx, &btn) in seq.iter().enumerate() {
            match btn {
                0 if d == 0 && f == 0 => {
                    o = cap_o;
                }
                1 if (2..=9).contains(&o) && f == 0 => {
                    d += 1;
                    o -= 2;
                }
                2 if d == 2 && f == 0 => {
                    f = 1;
                }
                _ => return false,
            }
            if !(0..=999).contains(&d) || !(0..=999).contains(&o) || !(0..=999).contains(&f) {
                return false;
            }
            if d == 2 && (1..=9).contains(&o) && f == 1 {
                return idx + 1 == seq.len();
            }
        }
        false
    };
    let ref_assign = |d0: i64, o0: i64, cap_o: i64, rem: usize, mask: u8| -> Option<&'static str> {
        for len in 1..=rem {
            let total = 3usize.pow(len as u32);
            for code in 0..total {
                let mut seq = [0usize; 4];
                let mut tmp = code;
                for s in (0..len).rev() {
                    seq[s] = tmp % 3;
                    tmp /= 3;
                }
                if seq[..len].iter().any(|&b| mask & (1 << b) == 0) {
                    continue;
                }
                if sim_assign(d0, o0, 0, &seq[..len], cap_o) {
                    return Some(assign_names[seq[0]]);
                }
            }
        }
        None
    };
    let mut assign_checked = 0usize;
    for cap_o in [4, 5, 6] {
        let brief = format!(
            "多表目标：深=2，氧=1至9，腾=1。按键效果：换瓶（深+0，氧={cap_o}，腾+0）；下潜（深+1，氧-2，腾+0）；完成（深+0，氧+0，腾=1）。按键前提：换瓶（深=0，腾=0）；下潜（氧=2至9，腾=0）；完成（深=2，腾=0）。读数不得为负。"
        );
        for d0 in [0, 1] {
            for o0 in [1, 3, 5] {
                for mask in 1u8..8 {
                    let legal: Vec<String> = (0..3)
                        .filter(|i| mask & (1 << i) != 0)
                        .map(|i| assign_names[i].to_owned())
                        .collect();
                    let (auth, cap_digest) = seal_auth(
                        "trial",
                        "#40",
                        "trial_action",
                        "choice",
                        json!({"type": "string", "enum": legal}),
                    );
                    for rem in 1..=4 {
                        let view = json!({
                            "slot_id": "trial",
                            "capability_table_digest": cap_digest,
                            "epoch": 1,
                            "rev": 2,
                            "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                            "state_brief": {
                                "trial": {
                                    "id": "sim-assign",
                                    "turn": 0,
                                    "remaining": rem,
                                    "status": "playing",
                                    "objective": brief,
                                    "state": {"深": d0, "氧": o0, "腾": 0},
                                    "legal": legal
                                }
                            }
                        });
                        let hub = BenchHub(Rc::new(RefCell::new((auth.clone(), view))));
                        let mut agent = Agent::new(
                            hub,
                            "trial".into(),
                            Memory(PathBuf::from("target/perf-assign-unused.sqlite")),
                            None,
                        )
                        .local_policy(false, false);
                        agent.command(&json!({"op": "open"})).unwrap();
                        let ask = agent.command(&json!({"op": "ask_next"})).unwrap();
                        assert_eq!(
                            ask["choice"].as_str(),
                            ref_assign(d0, o0, cap_o, rem, mask),
                            "cap_o={cap_o} d0={d0} o0={o0} mask={mask} rem={rem}"
                        );
                        assign_checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(assign_checked, 504);

    // 4. Exhaustive independent simulation for multiplicative TermOp::Mul (`表*N`) + Set + unlock.
    let mul_names = ["手摇", "倍压", "点灯"];
    let sim_mul = |mut e: i64, seq: &[usize], goal_e: i64, factor: i64| -> bool {
        let mut lamp = 0i64;
        for (idx, &btn) in seq.iter().enumerate() {
            match btn {
                0 => e += 1,
                1 if (1..=4).contains(&e) => e *= factor,
                2 if e == goal_e && lamp == 0 => lamp = 1,
                _ => return false,
            }
            if !(0..=999).contains(&e) {
                return false;
            }
            if e == goal_e && lamp == 1 {
                return idx + 1 == seq.len();
            }
        }
        false
    };
    let ref_mul =
        |e0: i64, goal_e: i64, factor: i64, rem: usize, mask: u8| -> Option<&'static str> {
            let can_use = |b: usize| -> bool {
                if b == 2 && e0 != goal_e {
                    true
                } else {
                    mask & (1 << b) != 0
                }
            };
            for len in 1..=rem {
                let total = 3usize.pow(len as u32);
                for code in 0..total {
                    let mut seq = [0usize; 5];
                    let mut tmp = code;
                    for s in (0..len).rev() {
                        seq[s] = tmp % 3;
                        tmp /= 3;
                    }
                    if seq[..len].iter().any(|&b| !can_use(b)) {
                        continue;
                    }
                    if sim_mul(e0, &seq[..len], goal_e, factor) {
                        return Some(mul_names[seq[0]]);
                    }
                }
            }
            None
        };
    let (mul_auth, mul_digest) = seal_auth(
        "trial",
        "#40",
        "trial_action",
        "choice",
        json!({"type": "string", "enum": mul_names}),
    );
    let mut mul_checked = 0usize;
    for (factor, goal_e) in [(2, 4), (2, 5), (3, 6)] {
        let brief = format!(
            "多表目标：电={goal_e}，灯=1。按键效果：手摇（电+1，灯+0）；倍压（电*{factor}，灯+0）；点灯（电+0，灯=1）。按键前提：倍压（电=1至4）；点灯（电={goal_e}，灯=0）。满足前提后开放：点灯。读数不得为负。"
        );
        for e0 in [0, 1, 2, goal_e] {
            for mask in 1u8..8 {
                let legal: Vec<String> = (0..3)
                    .filter(|&i| mask & (1 << i) != 0 && (i != 2 || e0 == goal_e))
                    .map(|i| mul_names[i].to_owned())
                    .collect();
                for rem in 1..=5 {
                    let view = json!({
                        "slot_id": "trial",
                        "capability_table_digest": mul_digest,
                        "epoch": 1,
                        "rev": 2,
                        "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
                        "state_brief": {
                            "trial": {
                                "id": "sim-mul",
                                "turn": 0,
                                "remaining": rem,
                                "status": "playing",
                                "objective": brief,
                                "state": {"电": e0, "灯": 0},
                                "legal": legal
                            }
                        }
                    });
                    let hub = BenchHub(Rc::new(RefCell::new((mul_auth.clone(), view))));
                    let mut agent = Agent::new(
                        hub,
                        "trial".into(),
                        Memory(PathBuf::from("target/perf-mul-unused.sqlite")),
                        None,
                    )
                    .local_policy(false, false);
                    agent.command(&json!({"op": "open"})).unwrap();
                    let ask = agent.command(&json!({"op": "ask_next"})).unwrap();
                    assert_eq!(
                        ask["choice"].as_str(),
                        ref_mul(e0, goal_e, factor, rem, mask),
                        "factor={factor} goal_e={goal_e} e0={e0} mask={mask} rem={rem}"
                    );
                    mul_checked += 1;
                }
            }
        }
    }
    assert_eq!(mul_checked, 420);
}

#[test]
fn sokoban_packed_search_matches_legacy_vec_reference_across_boards_masks_and_limits() {
    use std::collections::{HashSet, VecDeque};

    const DIRS: [&str; 4] = ["up", "down", "left", "right"];

    // Verbatim pre-optimization Vec<usize> reference implementation.
    #[derive(Clone, Hash, Eq, PartialEq)]
    struct RefPos {
        player: usize,
        boxes: Vec<usize>,
    }
    struct RefBoard {
        cells: Vec<u8>,
        stride: usize,
        start: RefPos,
    }
    impl RefBoard {
        fn parse(rows: &[&str]) -> Self {
            let width = rows[0].len();
            let stride = width + 2;
            let mut cells = vec![b'#'; stride * (rows.len() + 2)];
            let mut player = None;
            let mut boxes = Vec::new();
            for (y, row) in rows.iter().enumerate() {
                for (x, c) in row.bytes().enumerate() {
                    let i = (y + 1) * stride + x + 1;
                    match c {
                        b'@' | b'+' => {
                            player = Some(i);
                        }
                        b'$' | b'*' => boxes.push(i),
                        _ => (),
                    }
                    cells[i] = match c {
                        b'+' | b'*' => b'.',
                        b'@' | b'$' => b' ',
                        _ => c,
                    };
                }
            }
            Self {
                cells,
                stride,
                start: RefPos {
                    player: player.unwrap(),
                    boxes,
                },
            }
        }
        fn neighbor(&self, i: usize, d: usize) -> usize {
            match d {
                0 => i - self.stride,
                1 => i + self.stride,
                2 => i - 1,
                _ => i + 1,
            }
        }
        fn corner(&self, i: usize) -> bool {
            let wall = |d| self.cells[self.neighbor(i, d)] == b'#';
            self.cells[i] != b'.' && (wall(0) || wall(1)) && (wall(2) || wall(3))
        }
        fn step(&self, s: &RefPos, d: usize) -> Option<RefPos> {
            let player = self.neighbor(s.player, d);
            if self.cells[player] == b'#' {
                return None;
            }
            let mut boxes = s.boxes.clone();
            if let Ok(idx) = boxes.binary_search(&player) {
                let dst = self.neighbor(player, d);
                if self.cells[dst] == b'#' || boxes.binary_search(&dst).is_ok() {
                    return None;
                }
                boxes[idx] = dst;
                boxes.sort_unstable();
            }
            Some(RefPos { player, boxes })
        }
        fn search(&self, allowed: [bool; 4], limit: usize) -> (Vec<String>, &'static str) {
            let stop = |reason| (Vec::new(), reason);
            if self.start.boxes.iter().any(|&i| self.corner(i)) {
                return stop("box_in_non_goal_corner");
            }
            if self.start.boxes.len() > 8 {
                return stop("search_budget_reached");
            }
            if self.start.boxes.is_empty() {
                return stop("no_visible_boxes");
            }
            let mut seen = HashSet::from([self.start.clone()]);
            let mut queue = VecDeque::from([(self.start.clone(), None)]);
            while let Some((s, first)) = queue.pop_front() {
                for d in 0..4 {
                    if !allowed[d] {
                        continue;
                    }
                    let Some(next) = self.step(&s, d) else {
                        continue;
                    };
                    if next.boxes.iter().any(|&i| self.corner(i)) {
                        continue;
                    }
                    let first = first.unwrap_or(d);
                    if next.boxes.iter().all(|&i| self.cells[i] == b'.') {
                        return (
                            vec![DIRS[first].to_owned()],
                            "first_step_on_visible_goal_route",
                        );
                    }
                    if seen.insert(next.clone()) {
                        if seen.len() > limit {
                            return stop("search_budget_reached");
                        }
                        queue.push_back((next, Some(first)));
                    }
                }
            }
            stop(if allowed.iter().all(|v| *v) {
                "no_route_on_visible_board"
            } else {
                "no_route_with_permitted_directions"
            })
        }
    }

    let boards: &[&[&str]] = &[
        &["#####", "# @ #", "#####"],                             // 0 boxes
        &["######", "#$ @.#", "######"],                          // initial corner
        &["######", "# @$.#", "######"],                          // 1-step win
        &["#######", "#@ $ .#", "#######"],                       // 2-step linear
        &["######", "# @* #", "######"],                          // box already on goal
        &["#######", "# . . #", "# $ $ #", "#  @  #", "#######"], // 2-box puzzle
        &["#########", "# @ $ #.#", "#   $ #.#", "#########"],    // unreachable closed
        &[
            "###########",
            "#         #",
            "# $$$$$$$$#",
            "# ........#",
            "#    @    #",
            "###########",
        ], // 8 boxes (max supported)
        &[
            "############",
            "#          #",
            "# $$$$$$$$$#",
            "# .........#",
            "#    @     #",
            "############",
        ], // 9 boxes -> search_budget_reached
        &[
            "############",
            "#$         #",
            "# $$$$$$$$ #",
            "# .........#",
            "#    @     #",
            "############",
        ], // 9 boxes WITH corner -> box_in_non_goal_corner precedes >8!
        &[
            "#################",
            "#               #",
            "#     $$$$$     #",
            "##### ..+.. #####",
            "#################",
        ], // 5-box dead-corridor board (unpruned RefBoard(8192) exhausts budget; pruned Board solves!)
        &["#######", "# $$  #", "# @ ..#", "#######"], // 2x2 wall-pair freeze deadlock
        &["#######", "# *.  #", "#  $  #", "#  @  #", "#######"], // 2x2 on-goal is NOT deadlocked
        &[
            "########", "#  #*  #", "#   $$ #", "#  @.*##", "#    .##", "########",
        ], // wall-free off-goal staircase freeze (no 2x2, no off-goal corner!)
        &["#######", "# $.$ #", "#  @ .#", "#######"], // wall-segment goal-capacity excess
        &["#######", "# $.  #", "# @$. #", "#######"], // solvable wall-cap=1 + second goal below
        &["#######", "# $ $ #", "#  @ .#", "#######"], // insufficient total goals (< box_count)
        &[
            "############",
            "#    ##    #",
            "# .#    .  #",
            "# $$ ##    #",
            "#    ## @  #",
            "############",
        ], // 2D one-way-valve pocket goal-starvation (bipartite Hall violation)
        &[
            "#########",
            "# ......#",
            "# $$$$$$#",
            "#   @   #",
            "#########",
        ], // 6-box compact board (`cell_len <= 256` -> exercises `Pos64<8>`!)
        &[
            "####################",
            "#                  #",
            "#                  #",
            "#                  #",
            "#                  #",
            "#                  #",
            "#                  #",
            "#                  #",
            "#      $$$$$       #",
            "#      .....       #",
            "#        @         #",
            "####################",
        ], // 5-box medium board (`256 < cell_len <= 512` -> exercises `Pos64<9>`!)
        &["#########", "##  $@ .#", "#########"],      // 1-box dead-end 1-wide corridor trap (left)
        &["#########", "##. @$  #", "#########"], // 1-box dead-end 1-wide corridor trap (right)
        &[
            "###########",
            "##. $ $   #",
            "#######   #",
            "#     @ . #",
            "###########",
        ], // 2-box gapped dead-end goal-tunnel overfill
        &["#######", "###.###", "#  $  #", "#  @  #", "#######"], // solvable T-junction (`orig_deg == 3`)
    ];

    let mut total_checks = 0usize;
    let mut strict_wins_over_legacy = 0usize;
    let mut strict_proofs_over_legacy = 0usize;
    for (board_idx, rows) in boards.iter().enumerate() {
        let ref_board = RefBoard::parse(rows);
        for mask_bits in 0u8..16 {
            let allowed = [
                mask_bits & 1 != 0,
                mask_bits & 2 != 0,
                mask_bits & 4 != 0,
                mask_bits & 8 != 0,
            ];
            let enum_dirs: Vec<&str> = DIRS
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| allowed[*i])
                .map(|(_, d)| d)
                .collect();
            let (auth, cap_digest) = seal_auth(
                "slot-sokoban",
                "#20",
                "sokoban_move",
                "direction",
                json!({"type": "string", "enum": enum_dirs}),
            );
            let view = json!({
                "slot_id": "slot-sokoban",
                "capability_table_digest": cap_digest,
                "epoch": 1,
                "rev": 2,
                "active_methods": [{"method_id": "#20", "actor": "player", "readiness": "ready", "targets": []}],
                "state_brief": {
                    "sokoban": {"format": "sokoban/ascii-v1", "moves": 0, "won": false, "board": rows}
                }
            });

            let oracle = ref_board.search(allowed, 65_536);
            let limits: &[usize] = if board_idx == 10 {
                &[1, 2, 5, 32, 256, 8192]
            } else {
                &[1, 2, 3, 5, 16, 64, 512]
            };
            for &limit in limits {
                let legacy = ref_board.search(allowed, limit);
                let hub = BenchHub(Rc::new(RefCell::new((auth.clone(), view.clone()))));
                let db = PathBuf::from("target/perf-eq-unused.sqlite");
                let mut agent = Agent::new(hub, "slot-sokoban".into(), Memory(db), None)
                    .local_policy(false, false)
                    .with_search_limit(limit)
                    .unwrap();
                agent.command(&json!({"op": "open"})).unwrap();
                let obs = agent.command(&json!({"op": "observe"})).unwrap();
                let actual_choice = obs["suggestion"]["choice"].as_str().map(str::to_owned);
                let actual_stop = obs["stop_reason"].as_str();

                // 1. Dominance on routes: whenever legacy solved within `limit`, new solver
                //    must also solve with the EXACT same canonical shortest first move.
                if let Some(leg_move) = legacy.0.first() {
                    assert_eq!(
                        actual_choice.as_deref(),
                        Some(leg_move.as_str()),
                        "board={board_idx} mask={mask_bits} limit={limit}"
                    );
                    assert_eq!(actual_stop, None);
                }

                // 2. Optimality & soundness when new solver finds a route:
                if let Some(act_move) = &actual_choice {
                    assert_eq!(actual_stop, None);
                    if oracle.1 != "search_budget_reached" {
                        assert_eq!(
                            Some(act_move.as_str()),
                            oracle.0.first().map(String::as_str),
                            "new solver found route that disagrees with complete oracle: board={board_idx} mask={mask_bits} limit={limit}"
                        );
                    } else {
                        // Unpruned 65k oracle itself ran out of budget! Constructively roll out
                        // our solver step-by-step on `RefBoard` to prove a real winning trajectory.
                        let mut cur_rows: Vec<String> =
                            rows.iter().map(|r| (*r).to_owned()).collect();
                        let mut pos = ref_board.start.clone();
                        let mut solved_in_rollout = false;
                        for step_no in 0..64 {
                            let step_choice = if step_no == 0 {
                                act_move.clone()
                            } else {
                                let mut step_view = view.clone();
                                step_view["rev"] = json!(2 + step_no);
                                step_view["state_brief"]["sokoban"]["board"] = json!(cur_rows);
                                let step_hub =
                                    BenchHub(Rc::new(RefCell::new((auth.clone(), step_view))));
                                let mut step_agent = Agent::new(
                                    step_hub,
                                    "slot-sokoban".into(),
                                    Memory(PathBuf::from("target/perf-eq-unused.sqlite")),
                                    None,
                                )
                                .local_policy(false, false)
                                .with_search_limit(limit)
                                .unwrap();
                                step_agent.command(&json!({"op": "open"})).unwrap();
                                let o = step_agent.command(&json!({"op": "observe"})).unwrap();
                                o["suggestion"]["choice"]
                                    .as_str()
                                    .expect("rollout lost route before goal")
                                    .to_owned()
                            };
                            let d = DIRS.iter().position(|&name| name == step_choice).unwrap();
                            assert!(allowed[d], "disallowed move in rollout");
                            pos = ref_board.step(&pos, d).expect("illegal step in rollout");
                            if pos.boxes.iter().all(|&i| ref_board.cells[i] == b'.') {
                                solved_in_rollout = true;
                                break;
                            }
                            // Rebuild ASCII rows from `pos` for next independent stateless query.
                            let w = rows[0].len();
                            cur_rows = (0..rows.len())
                                .map(|y| {
                                    (0..w)
                                        .map(|x| {
                                            let idx = (y + 1) * ref_board.stride + x + 1;
                                            let base = ref_board.cells[idx];
                                            if idx == pos.player {
                                                if base == b'.' {
                                                    '+'
                                                } else {
                                                    '@'
                                                }
                                            } else if pos.boxes.binary_search(&idx).is_ok() {
                                                if base == b'.' {
                                                    '*'
                                                } else {
                                                    '$'
                                                }
                                            } else {
                                                base as char
                                            }
                                        })
                                        .collect()
                                })
                                .collect();
                        }
                        assert!(
                            solved_in_rollout,
                            "constructive rollout did not reach goal within 64 steps"
                        );
                    }
                    if legacy.0.is_empty() {
                        strict_wins_over_legacy += 1;
                    }
                } else {
                    // 3. Soundness of impossibility proofs: if new solver proves no route
                    //    (not merely budget reached) and 65k oracle completed, oracle must agree!
                    let stop = actual_stop.expect("missing stop_reason");
                    if matches!(
                        stop,
                        "box_in_non_goal_corner"
                            | "no_route_on_visible_board"
                            | "no_route_with_permitted_directions"
                            | "no_visible_boxes"
                    ) && oracle.1 != "search_budget_reached"
                    {
                        assert!(
                            oracle.0.is_empty(),
                            "false negative proof {stop} on solvable board={board_idx} mask={mask_bits} limit={limit}, oracle={oracle:?}"
                        );
                    }
                    if matches!(
                        stop,
                        "no_route_on_visible_board" | "no_route_with_permitted_directions"
                    ) && legacy.1 == "search_budget_reached"
                    {
                        strict_proofs_over_legacy += 1;
                    }
                }
                total_checks += 1;
            }
        }
    }
    assert!(total_checks > 1_200, "total_checks={total_checks}");
    assert!(
        strict_wins_over_legacy >= 1,
        "expected 4-box board solved at 8192"
    );
    assert!(
        strict_proofs_over_legacy >= 1,
        "expected deadlocked boards proven earlier"
    );

    // Allocation bounds on boundary, newly solved 5-box, and worst-case 8192-budget projections.
    let (s_corner, v_corner, _) = sokoban_fixture(&["######", "#$ @.#", "######"]);
    assert_eq!(count_allocs(|| s_corner.project(&v_corner).unwrap()).1, 0);

    let (s_freeze, v_freeze, _) = sokoban_fixture(&["#######", "# $$  #", "# @ ..#", "#######"]);
    assert_eq!(count_allocs(|| s_freeze.project(&v_freeze).unwrap()).1, 0);

    let (s_tunnel, v_tunnel, _) = sokoban_fixture(&[
        "###########",
        "##. $ $   #",
        "#######   #",
        "#     @ . #",
        "###########",
    ]);
    let (f_tunnel, tunnel_allocs, _) = count_allocs(|| s_tunnel.project(&v_tunnel).unwrap());
    assert_eq!(f_tunnel.reason, Some("no_route_on_visible_board"));
    assert_eq!(tunnel_allocs, 0);

    let (s_win1, v_win1, _) = sokoban_fixture(&["######", "# @$.#", "######"]);
    assert_eq!(count_allocs(|| s_win1.project(&v_win1).unwrap()).1, 2);

    let five_corridor_rows: &[&str] = &[
        "#################",
        "#               #",
        "#     $$$$$     #",
        "##### ..+.. #####",
        "#################",
    ];
    let (s_five, v_five, _) = sokoban_fixture(five_corridor_rows);
    assert_eq!(
        RefBoard::parse(five_corridor_rows).search([true; 4], 8192),
        (Vec::<String>::new(), "search_budget_reached")
    );
    let (f_five, five_allocs, _) = count_allocs(|| s_five.project(&v_five).unwrap());
    assert_eq!(f_five.reason, Some("first_step_on_visible_goal_route"));
    assert_eq!(f_five.legal.len(), 1);
    assert!(five_allocs <= 32, "five_allocs={five_allocs}");

    let (s_worst, v_worst, _) = sokoban_fixture(&[
        "###########",
        "#   ...   #",
        "#  $$$$$  #",
        "#    @    #",
        "#   $     #",
        "#   ...   #",
        "###########",
    ]);
    let worst_allocs = count_allocs(|| s_worst.project(&v_worst).unwrap()).1;
    assert!(worst_allocs <= 32, "worst_allocs={worst_allocs}");
}
