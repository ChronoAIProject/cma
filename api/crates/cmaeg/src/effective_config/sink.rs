//! A single bounded startup line, independent of the turn-trace queue.
use cma_effective_config::SanitizedSnapshot;
use std::{io::Write, sync::Arc, time::Duration};
use tokio::sync::oneshot;

#[derive(Default)]
pub(crate) struct Completion(Option<oneshot::Receiver<()>>);

impl Completion {
    pub(crate) async fn finish(self) {
        if let Some(done) = self.0 {
            // Stdout backpressure should neither stop serving nor delay shutdown.
            let _ = tokio::time::timeout(Duration::from_millis(100), done).await;
        }
    }
}

pub(super) fn emit(snapshot: Arc<SanitizedSnapshot>) -> Completion {
    emit_with(
        move |line| {
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(line).and_then(|()| stdout.flush())
        },
        snapshot,
    )
}

fn emit_with(
    write: impl FnOnce(&[u8]) -> std::io::Result<()> + Send + 'static,
    snapshot: Arc<SanitizedSnapshot>,
) -> Completion {
    let (done, completion) = oneshot::channel();
    let worker = std::thread::Builder::new()
        .name("effective-config".into())
        .spawn(move || {
            if write(&snapshot.event_line()).is_err() {
                tracing::warn!("effective_config_write_failed");
            }
            let _ = done.send(());
        });
    if worker.is_err() {
        tracing::warn!("effective_config_writer_unavailable");
        return Completion::default();
    }
    Completion(Some(completion))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_effective_config::{Mode, Recorder, StartupMetadata};

    fn snapshot() -> Arc<SanitizedSnapshot> {
        let recorder = Recorder::new(super::super::registry::registry(), Mode::Execution);
        Arc::new(
            recorder
                .freeze(StartupMetadata::current("").unwrap())
                .unwrap(),
        )
    }

    #[tokio::test]
    async fn output_keeps_the_preencoded_large_payload_in_one_event() {
        let snapshot = snapshot();
        let (send, receive) = oneshot::channel();
        emit_with(
            move |bytes| {
                send.send(bytes.to_vec()).unwrap();
                Ok(())
            },
            snapshot.clone(),
        )
        .finish()
        .await;
        let line = receive.await.unwrap();
        assert!(line.len() > 2 * 1024);
        assert_eq!(line.iter().filter(|byte| **byte == b'\n').count(), 1);
        assert!(line.ends_with(b"}\n"));
        let payload_offset = line.len() - snapshot.bytes().len() - 2;
        assert_eq!(&line[payload_offset..line.len() - 2], snapshot.bytes());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_output_does_not_hold_shutdown() {
        let (release, gate) = std::sync::mpsc::channel();
        let completion = emit_with(
            move |_| {
                gate.recv().expect("fixture release");
                Err(std::io::Error::other("synthetic output failure"))
            },
            snapshot(),
        );
        completion.finish().await;
        release.send(()).unwrap();
    }
}
