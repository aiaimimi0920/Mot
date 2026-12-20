//! A transiently reserved port is not a worker identity. Verify the opposite
//! half of this exact established connection before sending even the WS hello.
use std::mem::{align_of, offset_of, size_of};
use std::net::{Ipv4Addr, TcpStream};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetTcpTable2, MIB_TCPROW2, MIB_TCPTABLE2, MIB_TCP_STATE_ESTAB,
};

pub(super) fn verify(stream: &TcpStream, worker_pid: u32) -> Result<(), String> {
    let local = stream
        .local_addr()
        .map_err(|_| "sherpa_local_address_failed")?;
    let remote = stream
        .peer_addr()
        .map_err(|_| "sherpa_peer_address_failed")?;
    let loopback = Ipv4Addr::LOCALHOST;
    if local.ip() != loopback || remote.ip() != loopback {
        return Err("sherpa_peer_not_loopback".into());
    }
    let address = u32::from_ne_bytes(loopback.octets());
    let mut bytes = 16 * 1024u32;
    // The table can grow while queried. Bound both the allocation and retries.
    for _ in 0..3 {
        if bytes < size_of::<MIB_TCPTABLE2>() as u32 || bytes > 16 * 1024 * 1024 {
            break;
        }
        let mut words = vec![0u32; (bytes as usize).div_ceil(4)];
        let table = words.as_mut_ptr().cast::<MIB_TCPTABLE2>();
        // SAFETY: u32 alignment fits both structures. The OS receives no
        // more bytes than allocated. Check the flexible array before indexing.
        const _: () = assert!(align_of::<MIB_TCPTABLE2>() == align_of::<u32>());
        let code = unsafe { GetTcpTable2(table, &mut bytes, 0) };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if code != NO_ERROR {
            return Err(format!("sherpa_peer_lookup_failed: {code}"));
        }
        let count = words[0] as usize;
        let offset = offset_of!(MIB_TCPTABLE2, table);
        if count > (words.len() * 4 - offset) / size_of::<MIB_TCPROW2>() {
            return Err("sherpa_peer_invalid_table".into());
        }
        // SAFETY: the initialized, aligned array is in bounds as checked above;
        // MIB_TCPROW2 consists exclusively of integer fields.
        let rows = unsafe {
            std::slice::from_raw_parts(words.as_ptr().byte_add(offset).cast::<MIB_TCPROW2>(), count)
        };
        let matches = rows.iter().any(|row| {
            row.dwState == MIB_TCP_STATE_ESTAB as u32
                && row.dwOwningPid == worker_pid
                && row.dwLocalAddr == address
                && row.dwRemoteAddr == address
                && u16::from_be(row.dwLocalPort as u16) == remote.port()
                && u16::from_be(row.dwRemotePort as u16) == local.port()
        });
        return matches
            .then_some(())
            .ok_or_else(|| "sherpa_peer_owner_mismatch".into());
    }
    Err("sherpa_peer_table_unavailable".into())
}

#[test]
fn an_established_loopback_stream_does_not_authorize_another_pid() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_server, _) = listener.accept().unwrap();
    verify(&client, std::process::id()).unwrap();
    assert_eq!(
        verify(&client, std::process::id() ^ 1).unwrap_err(),
        "sherpa_peer_owner_mismatch"
    );
}
