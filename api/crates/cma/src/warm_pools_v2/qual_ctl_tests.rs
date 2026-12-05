//! G4b: the qualification control protocol the Gate 2 suite's `WPV2_QUAL_CTL` drives.
use std::sync::atomic::AtomicU32;

use cma_qualification::warm_pool::{Replay, ReplayFuture};

use super::*;

fn leaked() -> &'static WarmPoolRegistry {
    Box::leak(Box::new(WarmPoolRegistry::default()))
}

struct Counter(AtomicU32);

impl Replay for Counter {
    fn replay(&self) -> ReplayFuture<'_> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            true
        })
    }
}

#[tokio::test]
async fn arms_hold_replay_and_release_through_the_suite_protocol() {
    let registry = leaked();
    let control = Control::new(registry, "am-0".into());
    assert_eq!(
        control.handle("caps").await,
        json!({ "max_hold_ms": 180_000, "max_arms": 32 })
    );
    for (line, reason) in [
        ("arm wp.unknown idem", "unknown failpoint"),
        (
            "arm wp.claim.after_txn1 idem --hold-ms",
            "unknown or incomplete arm option",
        ),
        (
            "arm wp.claim.after_txn1 idem --hold-ms 180001",
            "failpoint reach window or hold is out of bounds",
        ),
        (
            "arm wp.claim.after_txn1 idem --arm-id bad/id",
            "unknown or incomplete arm option",
        ),
        ("wait missing 1", "unknown arm"),
        ("replay missing 1", "unknown arm"),
        ("alias idem", "unknown command"),
    ] {
        assert_eq!(control.handle(line).await["error"], reason, "{line}");
    }

    // PE decision D3: a 150 s hold (8.1-5 cooldown plus headroom) is accepted.
    assert_eq!(
        control
            .handle("arm wp.claim.after_txn1 idem --hold-ms 150000 --arm-id fp1")
            .await,
        json!({ "arm_id": "fp1" })
    );
    assert_eq!(
        control
            .handle("arm wp.adopt.before_txn2 idem --arm-id fp1")
            .await["error"],
        "the arm id is already in use"
    );
    assert_eq!(
        control.handle("wait fp1 0").await,
        json!({ "reached": false, "pod": null, "op_fence": null })
    );
    assert_eq!(
        control.handle("replay fp1 2").await,
        json!({ "replayed": 0 })
    );

    // Op 1B offers its claim key, Sandbox id and Sandbox name (the Idempotency-Key).
    let counter = Arc::new(Counter(AtomicU32::new(0)));
    let work = tokio::spawn({
        let counter = counter.clone();
        async move {
            registry
                .reach_replayable(
                    WarmPoolPoint::ClaimAfterTxn1,
                    &["claim-1", "sbx_1", "idem"],
                    Some(5),
                    Some(&*counter),
                )
                .await;
        }
    });
    let reached = control.handle("wait fp1 5").await;
    assert_eq!(reached["reached"], true);
    assert_eq!(reached["pod"], "am-0");
    assert_eq!(reached["op_fence"], 5);
    assert_eq!(reached["selector"], "idem");
    assert_eq!(
        control.handle("replay fp1 3").await,
        json!({ "replayed": 3 })
    );
    assert_eq!(counter.0.load(Ordering::SeqCst), 3);
    assert_eq!(
        control.handle("release fp1").await,
        json!({ "released": true })
    );
    assert_eq!(
        control.handle("release fp1").await,
        json!({ "released": false })
    );
    work.await.unwrap();

    // Aliases learned on another member arrive through the client.
    assert_eq!(
        control
            .handle("arm wp.cleanup.before_settle idem-2 --arm-id fp4")
            .await,
        json!({ "arm_id": "fp4" })
    );
    assert_eq!(
        control.handle("alias idem-2 claim-2 sbx_2").await,
        json!({ "aliased": 2 })
    );
}

#[tokio::test]
async fn the_socket_answers_one_json_line_and_refuses_paths_it_does_not_own() {
    let path = PathBuf::from(format!("/tmp/cma-wpv2-qual-{}.sock", std::process::id()));
    let listener = bind(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let (stop, stopped) = watch::channel(false);
    let server = tokio::spawn(serve(
        listener,
        Arc::new(Control::new(leaked(), "am-0".into())),
        stopped,
    ));
    // The in-pod relay is a blocking client; the server answers on this runtime.
    let ask = |line: &'static str| {
        let path = path.clone();
        tokio::task::spawn_blocking(move || exchange(&path, line))
    };
    let caps: Value = serde_json::from_str(&ask("caps").await.unwrap().unwrap()).unwrap();
    assert_eq!(caps, json!({ "max_hold_ms": 180_000, "max_arms": 32 }));
    let unknown: Value = serde_json::from_str(&ask("explode").await.unwrap().unwrap()).unwrap();
    assert_eq!(unknown["error"], "unknown command");
    stop.send(true).unwrap();
    server.await.unwrap();

    // A stale socket is replaced; anything else at the path is refused.
    drop(bind(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"not a socket").unwrap();
    assert_eq!(
        bind(&path).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        bind(Path::new("relative.sock")).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}
