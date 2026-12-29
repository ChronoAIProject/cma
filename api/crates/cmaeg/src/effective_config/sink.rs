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
    use crate::effective_config::{publish, registry, resolved, StartupConfiguration};
    use cma_effective_config::{
        Mode, Origin, Recorder, SnapshotReader, StartupMetadata, StartupSnapshotCell,
    };

    fn snapshot(build_revision: &str) -> Arc<SanitizedSnapshot> {
        let recorder = Recorder::new(registry::registry(), Mode::Execution);
        Arc::new(
            recorder
                .freeze(StartupMetadata::current(build_revision).unwrap())
                .unwrap(),
        )
    }

    #[tokio::test]
    async fn output_keeps_the_preencoded_large_payload_in_one_event() {
        let snapshot = snapshot(&"aB09cDeF".repeat(8));
        let (send, receive) = oneshot::channel();
        let line = tokio::time::timeout(Duration::from_secs(5), async {
            emit_with(
                move |bytes| {
                    send.send(bytes.to_vec()).unwrap();
                    Ok(())
                },
                snapshot.clone(),
            )
            .finish()
            .await;
            receive.await.unwrap()
        })
        .await
        .expect("snapshot writer did not return the encoded event");
        assert!(line.len() > 2 * 1024);
        assert_eq!(line.iter().filter(|byte| **byte == b'\n').count(), 1);
        assert!(line.ends_with(b"}\n"));
        let payload_offset = line.len() - snapshot.bytes().len() - 2;
        assert_eq!(&line[payload_offset..line.len() - 2], snapshot.bytes());
        let event: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(event["payload"]["service"], "event-gateway");
        assert_eq!(event["payload"]["build_revision"], "ab09cdef".repeat(8));
    }

    #[tokio::test]
    async fn startup_publisher_only_schedules_the_first_installation() {
        let cell = StartupSnapshotCell::new();
        let first = StartupConfiguration::new()
            .run(async {
                resolved(&registry::HTTP_PORT, 18_091, Origin::Derived);
                publish(&cell)
            })
            .await;
        assert!(first.0.is_some(), "the installer must schedule the output");
        let installed = cell.startup_snapshot().unwrap();
        first.finish().await;

        let retry = StartupConfiguration::new()
            .run(async {
                resolved(&registry::HTTP_PORT, 18_092, Origin::Derived);
                publish(&cell)
            })
            .await;
        assert!(retry.0.is_none(), "a refused installer must not emit");
        let readback = cell.startup_snapshot().unwrap();
        assert!(Arc::ptr_eq(&installed, &readback));
        let snapshot: serde_json::Value = serde_json::from_slice(readback.bytes()).unwrap();
        let port = snapshot["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "http_listener_port")
            .unwrap();
        assert_eq!(port["value"], "18091");
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_output_does_not_hold_shutdown() {
        use tokio::time::{sleep_until, Instant};

        // The writer cannot complete until release, even if its thread has not started.
        // Dropping release on a failed assertion also unblocks the writer.
        let (release, gate) = std::sync::mpsc::channel();
        let completion = emit_with(
            move |_| {
                gate.recv().map_err(std::io::Error::other)?;
                Err(std::io::Error::other("synthetic output failure"))
            },
            snapshot(""),
        );

        let start = Instant::now();
        let finish = completion.finish();
        tokio::pin!(finish);
        assert!(
            futures_util::poll!(&mut finish).is_pending(),
            "finish returned before waiting for the stalled writer"
        );
        sleep_until(start + Duration::from_millis(99)).await;
        assert!(
            futures_util::poll!(&mut finish).is_pending(),
            "finish returned before the 100 ms deadline"
        );

        sleep_until(start + Duration::from_millis(100)).await;
        assert!(
            futures_util::poll!(&mut finish).is_ready(),
            "finish must return at the 100 ms deadline"
        );
        release.send(()).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn finish_returns_when_the_writer_completes_before_the_deadline() {
        let (done, receiver) = oneshot::channel();
        let finish = Completion(Some(receiver)).finish();
        tokio::pin!(finish);
        assert!(futures_util::poll!(&mut finish).is_pending());

        tokio::time::sleep(Duration::from_millis(37)).await;
        done.send(()).unwrap();
        assert!(
            futures_util::poll!(&mut finish).is_ready(),
            "finish must return as soon as the writer completes"
        );
    }
}
