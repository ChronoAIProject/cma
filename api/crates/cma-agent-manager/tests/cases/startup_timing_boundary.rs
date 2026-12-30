use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_agent_manager::config::features::ManagedMachineUpdates;
use cma_agent_manager::startup_timing::{
    observe, observe_managed_machine_scope, record_progress, tracking_progress, Phase, Progress,
};
use futures_util::FutureExt;

#[tokio::test(start_paused = true)]
async fn progress_scope_extends_only_its_own_deadline() {
    let progress = Progress::new();
    assert!(!tracking_progress());
    record_progress();
    let stalled = progress.stalled(Duration::from_secs(3));
    tokio::pin!(stalled);
    progress
        .scope(async {
            assert!(tracking_progress());
            tokio::time::advance(Duration::from_secs(2)).await;
            assert!(stalled.as_mut().now_or_never().is_none());
            Phase::new("bindings").finish("ok", None);
            tokio::time::advance(Duration::from_secs(1)).await;
            assert!(stalled.as_mut().now_or_never().is_none());
            tokio::time::advance(Duration::from_secs(1)).await;
            Phase::new("bindings").finish("error", None);
            tokio::time::advance(Duration::from_secs(1)).await;
            assert_eq!(stalled.as_mut().now_or_never(), Some(()));
        })
        .await;
    assert!(!tracking_progress());
}

#[tokio::test]
async fn observations_keep_results_and_count_only_success() {
    let success = observe("bindings", async { Ok::<_, &str>(34) }, |count| {
        assert_eq!(*count, 34);
        Some(*count)
    })
    .await;
    assert_eq!(success, Ok(34));
    let refused = observe("bindings", async { Err::<usize, _>("unavailable") }, |_| {
        panic!("a failure has no item count");
    })
    .await;
    assert_eq!(refused, Err("unavailable"));
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<u8>>>);

impl Write for Trace {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Trace {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[test]
fn scope_and_cancellation_are_logged_once_without_payload() {
    let output = Trace::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(output.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("caller", content = "fixture-payload");
        let _guard = span.enter();
        observe_managed_machine_scope(ManagedMachineUpdates::Disabled, true);
        observe_managed_machine_scope(ManagedMachineUpdates::Disabled, false);
        drop(Phase::new("durable-startup"));
        Phase::new("ready-startup").finish("ok", Some(12));
    });
    let log = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(!log.contains("fixture-payload"));
    assert_eq!(log.lines().count(), 4);
    assert!(log.lines().any(|line| line.contains("WARN cma_startup:")
        && line.contains("mode=\"disabled\"")
        && line.contains("runtime_image_origin_enabled=true")));
    assert!(log.lines().any(|line| line.contains("INFO cma_startup:")
        && line.contains("mode=\"disabled\"")
        && line.contains("runtime_image_origin_enabled=false")));
    assert!(log
        .lines()
        .any(|line| line.contains("phase=\"durable-startup\"")
            && line.contains("outcome=\"cancelled\"")));
    assert!(log
        .lines()
        .any(|line| line.contains("phase=\"ready-startup\"")
            && line.contains("outcome=\"ok\"")
            && line.contains("item_count=12")));
}

#[tokio::test]
async fn either_shutdown_input_unblocks_waiting() {
    use cma_agent_manager::shutdown::signals::wait;
    use std::future::pending;

    for interrupt_is_first in [false, true] {
        let (interrupt, ctrl_c) = tokio::sync::oneshot::channel();
        let (signal, terminate) = tokio::sync::oneshot::channel();
        let waiter = wait(async { ctrl_c.await.unwrap() }, async {
            terminate.await.unwrap()
        });
        tokio::pin!(waiter);
        assert!(waiter.as_mut().now_or_never().is_none());
        if interrupt_is_first {
            interrupt.send(()).unwrap();
        } else {
            signal.send(()).unwrap();
        }
        assert_eq!(waiter.as_mut().now_or_never(), Some(()));
    }

    assert!(wait(pending(), pending()).now_or_never().is_none());
}
