//! Shared transport for the two recognition APIs and speech synthesis.
use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use ureq::native_tls::TlsConnector;

fn build(explicit: bool, tls: TlsConnector) -> ureq::Agent {
    let connect_ms = if explicit { 4_000 } else { 650 };
    // ureq 2 does not select native-tls just because its feature is enabled.
    ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .redirects(0)
        .timeout_connect(Duration::from_millis(connect_ms))
        // ureq's total timeout supersedes per-read/write timeouts. Keep it
        // inside both previous write budgets and the 12 s PTT reply window.
        .timeout(Duration::from_secs(10))
        .build()
}

fn agent(provider: &str) -> Result<&'static ureq::Agent, String> {
    static AUTO: OnceLock<ureq::Agent> = OnceLock::new();
    static CLOUD: OnceLock<ureq::Agent> = OnceLock::new();
    let explicit = provider.trim().eq_ignore_ascii_case("cloud");
    let pool = if explicit { &CLOUD } else { &AUTO };
    if let Some(client) = pool.get() {
        return Ok(client);
    }
    let tls = TlsConnector::new().map_err(|_| "cloud_voice_tls_init_failed")?;
    Ok(pool.get_or_init(|| build(explicit, tls)))
}

#[derive(Clone, Copy)]
pub(crate) enum Endpoint {
    Transcription,
    ChatAudio,
    Speech,
}

impl Endpoint {
    pub(crate) fn post(
        self,
        provider: &str,
        url: &str,
        key: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut req = agent(provider)?.post(url).set("Content-Type", content_type);
        if !key.trim().is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", key.trim()));
        }
        self.read(req.send_bytes(body))
    }

    fn read(self, result: Result<ureq::Response, ureq::Error>) -> Result<Vec<u8>, String> {
        let (context, kind, limit) = match self {
            Self::Transcription => ("cloud_audio_transcriptions_failed", "stt", 1 << 20),
            Self::ChatAudio => ("cloud_chat_audio_stt_failed", "stt", 1 << 20),
            Self::Speech => ("cloud_tts_http_failed", "tts", 16 << 20),
        };
        // A redirect with redirects(0) is still an Ok response. Never turn its
        // body into a command or a spoken reply. Do not echo URL or server text.
        let response = match result {
            Ok(response) if response.status() == 200 => response,
            Ok(response) | Err(ureq::Error::Status(_, response)) => {
                return Err(format!("{context}: HTTP {}", response.status()));
            }
            Err(ureq::Error::Transport(error)) => {
                return Err(format!("{context}: {:?}", error.kind()));
            }
        };
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cloud_{kind}_read_failed: {:?}", e.kind()))?;
        if bytes.len() > limit {
            return Err(format!("cloud_{kind}_response_too_large"));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_voice_agents_are_shared_by_policy() {
        let auto = agent("auto").unwrap();
        let cloud = agent(" CLOUD ").unwrap();
        assert!(std::ptr::eq(auto, agent("auto").unwrap()));
        assert!(std::ptr::eq(cloud, agent("cloud").unwrap()));
        assert!(!std::ptr::eq(auto, cloud));
    }

    #[test]
    #[ignore = "requires the private TLS server in tests/probe_voice_https.py"]
    fn trusted_loopback_certificate() {
        let ca = std::fs::read(std::env::var_os("MOT_TEST_TLS_CA").unwrap()).unwrap();
        let port: u16 = std::env::var("MOT_TEST_TLS_PORT").unwrap().parse().unwrap();
        for (explicit, path) in [(false, "auto"), (true, "cloud")] {
            let tls = TlsConnector::builder()
                .add_root_certificate(ureq::native_tls::Certificate::from_der(&ca).unwrap())
                .build()
                .unwrap();
            let url = format!("https://127.0.0.1:{port}/{path}");
            let result = build(explicit, tls).post(&url).send_bytes(b"fixture");
            assert_eq!(Endpoint::Speech.read(result).unwrap(), b"ok");
        }
    }
}
