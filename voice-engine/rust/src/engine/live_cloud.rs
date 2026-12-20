//! The pipeline may abandon a blocking HTTP exchange, not transfer it to a
//! new capture. Keep one spare slot so a revoked request cannot block a retry.
use super::*;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
pub(super) struct Uploads(Arc<AtomicUsize>);
struct Permit(Arc<AtomicUsize>);

impl Uploads {
    fn reserve(&self) -> Result<Permit, String> {
        self.0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 2).then_some(n + 1)
            })
            .map_err(|_| "cloud_stt_busy")?;
        Ok(Permit(Arc::clone(&self.0)))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl VoiceEngine {
    pub(super) fn capture_is_current(&self, id: Option<&Arc<str>>, epoch: u64) -> bool {
        match id {
            Some(id) => self.ptt_is_current(id),
            None => epoch == self.vad_epoch(),
        }
    }

    pub(super) fn transcribe_live_cloud(
        self: &Arc<Self>,
        cap: &ActiveUtteranceCapture,
        cfg: &AsrConfig,
    ) -> Result<(String, String), String> {
        let permit = self.cloud_uploads.reserve()?;
        let engine = Arc::downgrade(self);
        let id = cap.capture_id.clone();
        let epoch = cap.vad_epoch;
        let cfg = cfg.clone();
        // The original remains available for a genuine auto fallback.
        let pcm = cap.all_pcm_16k.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mot-voiced-cloud-stt".into())
            .spawn(move || {
                // Scheduling the worker can itself outlive this recording.
                if !engine
                    .upgrade()
                    .is_some_and(|engine| engine.capture_is_current(id.as_ref(), epoch))
                {
                    return;
                }
                let result = transcribe_cloud_openai(&cfg, &pcm);
                drop(permit);
                // A canceled owner has already dropped this private receiver.
                let _ = tx.send(result);
            })
            .map_err(|e| format!("start_cloud_stt_failed: {e}"))?;

        while self.capture_is_current(cap.capture_id.as_ref(), epoch) {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("cloud_stt_disconnected".into());
                }
            }
        }
        Err("cloud_stt_canceled".into())
    }
}

#[test]
fn abandoned_live_uploads_still_count_until_the_http_exchange_ends() {
    let uploads = Uploads::default();
    let first = uploads.reserve().unwrap();
    let replacement = uploads.reserve().unwrap();
    assert!(matches!(uploads.reserve(), Err(e) if e == "cloud_stt_busy"));
    drop(first);
    let next = uploads.reserve().unwrap();
    assert!(uploads.reserve().is_err());
    drop((replacement, next));
    assert_eq!(uploads.0.load(Ordering::Acquire), 0);
}
