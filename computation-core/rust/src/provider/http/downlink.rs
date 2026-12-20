use crate::provider::transport::RelayBridge;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

pub(super) fn serve(
    mut stream: impl Write,
    relay: &RelayBridge,
    hub_id: &str,
    stop: &AtomicBool,
) -> Result<(), String> {
    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream\r\n",
        "Cache-Control: no-cache\r\n",
        "Connection: close\r\n",
        "Access-Control-Allow-Origin: *\r\n",
        "\r\n",
        ": mot-provider-relay-ready\n\n"
    );
    // The response headers themselves are the Hub's readiness signal.
    let link = relay.http_downlink(hub_id)?;
    stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("sse_init_error: {e}"))?;

    while !stop.load(Ordering::Relaxed) {
        let frame = match link.rx.recv_timeout(Duration::from_secs(15)) {
            Ok(payload) => format!("data: {payload}\n\n"),
            Err(RecvTimeoutError::Timeout) => ": keepalive\n\n".to_string(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        stream
            .write_all(frame.as_bytes())
            .and_then(|_| stream.flush())
            .map_err(|e| format!("sse_write_error: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io;

    struct FirstRequest<'a> {
        relay: &'a RelayBridge,
        stop: &'a AtomicBool,
        deliveries: usize,
    }

    impl Write for FirstRequest<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.starts_with(b"HTTP/1.1 200") {
                // The Hub can open a session as soon as the first headers are
                // visible, even before flush returns. Queue without a reply.
                let err = self
                    .relay
                    .call_via_relay(
                        "hub",
                        "",
                        json!({"operation":"session.authorize"}),
                        Duration::ZERO,
                    )
                    .unwrap_err();
                assert_eq!(err, "relay_reply_timeout");
            } else {
                assert!(buf.starts_with(b"data: "));
                assert!(std::str::from_utf8(buf)
                    .unwrap()
                    .contains("session.authorize"));
                self.deliveries += 1;
                self.stop.store(true, Ordering::Relaxed);
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn ready_headers_accept_an_immediate_open_and_unregister_on_exit() {
        let relay = RelayBridge::new();
        let stop = AtomicBool::new(false);
        let mut writer = FirstRequest {
            relay: &relay,
            stop: &stop,
            deliveries: 0,
        };
        serve(&mut writer, &relay, "hub", &stop).unwrap();
        assert_eq!(writer.deliveries, 1);
        assert_eq!(relay.connected_hubs_count(), 0);
    }

    #[test]
    fn failed_ready_write_leaves_no_connected_hub() {
        let relay = RelayBridge::new();
        let mut buf = [];
        let err = serve(buf.as_mut_slice(), &relay, "hub", &AtomicBool::new(false)).unwrap_err();
        assert!(err.starts_with("sse_init_error"));
        assert_eq!(relay.connected_hubs_count(), 0);
    }

    #[test]
    fn old_stream_cannot_steal_requests_or_unregister_replacement() {
        let relay = RelayBridge::new();
        let old = relay.http_downlink("hub").unwrap();
        let new = relay.http_downlink("hub").unwrap();
        let queue = || {
            assert_eq!(
                relay
                    .call_via_relay("hub", "", json!({}), Duration::ZERO)
                    .unwrap_err(),
                "relay_reply_timeout"
            );
            new.rx.try_recv().unwrap();
        };
        queue();
        assert!(old.rx.try_recv().is_err());
        drop(old);
        queue();
        drop(new);
        assert_eq!(relay.connected_hubs_count(), 0);
    }
}
