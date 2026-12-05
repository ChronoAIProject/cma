//! G4b: the qualification control protocol the Gate 2 suite's `WPV2_QUAL_CTL` drives.
use std::{
    future::Future,
    pin::{pin, Pin},
    sync::atomic::AtomicU32,
    task::Poll,
};

use cma_qualification::warm_pool::{Replay, ReplayFuture};

use super::*;

const POD_UID: &str = "00000000-0000-4000-8000-0000000000a0";

fn incarnation() -> String {
    uuid::Uuid::new_v4().to_string()
}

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
    let control = Control::new(registry, "am-0".into(), Some(POD_UID.into()), incarnation());
    let member = control.member();
    assert_eq!(member["pod"], "am-0");
    assert_eq!(member["pod_uid"], POD_UID);
    assert!(member["incarnation"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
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
        json!({
            "reached": false,
            "arm_id": "fp1",
            "member": member,
            "pod": null,
            "op_fence": null,
        })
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
                    WarmPoolHolder {
                        op_id: Some("op-1"),
                        op_fence: Some(5),
                        claim_name: Some("asbx-claim-1"),
                        claim_uid: None,
                        sandbox_id: Some("sbx_1"),
                        pool_id: Some("pool-a"),
                    },
                    Some(&*counter),
                )
                .await;
        }
    });
    let reached = control.handle("wait fp1 5").await;
    assert_eq!(reached["reached"], true);
    assert_eq!(reached["arm_id"], "fp1");
    assert_eq!(reached["member"], member);
    assert_eq!(reached["pod"], "am-0");
    assert_eq!(reached["pod_uid"], POD_UID);
    assert_eq!(reached["incarnation"], member["incarnation"]);
    assert_eq!(reached["point"], "wp.claim.after_txn1");
    assert_eq!(reached["op_id"], "op-1");
    assert_eq!(reached["op_fence"], 5);
    assert_eq!(reached["claim_name"], "asbx-claim-1");
    assert_eq!(reached["sandbox_id"], "sbx_1");
    assert_eq!(reached["pool_id"], "pool-a");
    assert_eq!(reached["selector"], "idem");
    assert_eq!(reached["selectors"], json!(["claim-1", "sbx_1", "idem"]));
    assert_eq!(reached["hold_ms"], 150_000);
    let reached_at = reached["reached_at_ms"].as_u64().unwrap();
    assert!(reached_at > 0);
    assert_eq!(reached["release_at_ms"], reached_at + 150_000);
    assert!(reached["reached_mono_ms"].as_u64().is_some());
    assert_eq!(
        control.handle("replay fp1 3").await,
        json!({ "replayed": 3 })
    );
    assert_eq!(counter.0.load(Ordering::SeqCst), 3);
    // The holder itself reports that this release resumed it, and when.
    let released = control.handle("release fp1").await;
    assert_eq!(released["released"], true);
    assert_eq!(released["release_cause"], "released");
    assert_eq!(released["reached"], true);
    assert_eq!(released["arm_id"], "fp1");
    assert_eq!(released["member"], member);
    assert_eq!(released["pod_uid"], POD_UID);
    assert_eq!(released["op_id"], "op-1");
    assert_eq!(released["op_fence"], 5);
    // The release names the same typed claim the wait reported.
    for field in ["claim_name", "sandbox_id", "pool_id"] {
        assert_eq!(released[field], reached[field], "{field}");
    }
    assert_eq!(released["reached_at_ms"], reached_at);
    let released_at = released["released_at_ms"].as_u64().unwrap();
    assert!(released_at >= reached_at);
    assert_eq!(released["resumed_at_ms"], released_at);
    assert_eq!(released["released_mono_ms"], released["resumed_mono_ms"]);
    assert!(released["held_ms"].as_u64().is_some());
    assert_eq!(
        control.handle("release fp1").await,
        json!({
            "released": false,
            "release_cause": "unknown_arm",
            "reached": false,
            "arm_id": "fp1",
            "member": member,
            "pod": "am-0",
            "pod_uid": POD_UID,
            "incarnation": member["incarnation"],
        })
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
        Arc::new(Control::new(leaked(), "am-0".into(), None, incarnation())),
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

#[tokio::test(start_paused = true)]
async fn an_expired_hold_or_another_members_disarm_is_never_a_release() {
    let registry = leaked();
    let holder = Control::new(registry, "am-0".into(), Some(POD_UID.into()), incarnation());
    let other = Control::new(leaked(), "am-1".into(), None, incarnation());
    for control in [&holder, &other] {
        assert_eq!(
            control
                .handle(
                    "arm wp.reconcile.before_provider_write pool-a --hold-ms 10000 --arm-id fp5"
                )
                .await,
            json!({ "arm_id": "fp5" })
        );
    }
    let work = tokio::spawn(async move {
        registry
            .reach(
                WarmPoolPoint::ReconcileBeforeProviderWrite,
                &["pool-a"],
                WarmPoolHolder {
                    op_id: Some("op-5"),
                    op_fence: Some(9),
                    pool_id: Some("pool-a"),
                    ..WarmPoolHolder::default()
                },
            )
            .await
    });
    let reached = holder.handle("wait fp5 5").await;
    assert_eq!(reached["reached"], true);
    assert_eq!(reached["op_id"], "op-5");
    assert_eq!(reached["op_fence"], 9);
    assert_eq!(reached["pool_id"], "pool-a");
    assert_eq!(reached["claim_name"], Value::Null);
    assert_eq!(reached["claim_uid"], Value::Null);
    assert_eq!(reached["hold_ms"], 10_000);

    // The hold ends before the client releases: the holder resumed on expiry.
    tokio::time::sleep(Duration::from_secs(11)).await;
    // The holder's own record and both replies name the same hold.
    let hold_id = work.await.unwrap().unwrap();
    assert_eq!(reached["hold_id"], hold_id);
    let expired = holder.handle("release fp5").await;
    assert_eq!(expired["hold_id"], hold_id);
    assert_eq!(expired["released"], false);
    assert_eq!(expired["release_cause"], "hold_expired");
    assert_eq!(expired["reached"], true);
    assert_eq!(expired["op_id"], "op-5");
    assert_eq!(expired["held_ms"], 10_000);
    assert!(expired["resumed_at_ms"].as_u64().is_some());
    assert_eq!(expired["released_at_ms"], Value::Null);
    assert_eq!(expired["released_mono_ms"], Value::Null);

    // Another member held nothing: it only disarms its own arm.
    let disarmed = other.handle("release fp5").await;
    assert_eq!(disarmed["released"], false);
    assert_eq!(disarmed["release_cause"], "disarmed");
    assert_eq!(disarmed["reached"], false);
    assert_eq!(disarmed["arm_id"], "fp5");
    assert_eq!(disarmed["pod"], "am-1");
    assert_eq!(disarmed["member"]["pod"], "am-1");
    assert_eq!(disarmed["pod_uid"], Value::Null);
    assert_eq!(disarmed.get("released_at_ms"), None);
}

/// Poll `future` once; it does not run again until the caller polls it.
async fn poll_once<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut future = Some(future);
    std::future::poll_fn(|cx| Poll::Ready(future.take().unwrap().poll(cx))).await
}

#[tokio::test(start_paused = true)]
async fn a_release_counts_only_if_issued_before_the_deadline_however_late_it_is_observed() {
    // (release issued at, holder next polled at, credited) for a 10 s hold. The
    // holder is not polled between, so its timer and the release are both ready.
    for (issued_s, observed_s, credited) in [(4, 12, true), (10, 10, false), (11, 12, false)] {
        let registry = leaked();
        let control = Control::new(registry, "am-0".into(), Some(POD_UID.into()), incarnation());
        assert_eq!(
            control
                .handle("arm wp.cleanup.before_settle claim-4 --hold-ms 10000 --arm-id fp4")
                .await,
            json!({ "arm_id": "fp4" })
        );
        let mut holder = pin!(registry.reach(
            WarmPoolPoint::CleanupBeforeSettle,
            &["claim-4", "sbx_4"],
            WarmPoolHolder {
                op_id: Some("op-4"),
                op_fence: Some(4),
                claim_name: Some("asbx-claim-4"),
                claim_uid: None,
                sandbox_id: Some("sbx_4"),
                pool_id: Some("pool-a"),
            },
        ));
        assert!(poll_once(holder.as_mut()).await.is_pending());
        let reached = control.handle("wait fp4 0").await;
        assert_eq!(reached["reached"], true);
        assert_eq!(reached["claim_name"], "asbx-claim-4");

        tokio::time::advance(Duration::from_secs(issued_s)).await;
        // The release is issued now; its reply waits for the holder's report.
        let mut release = pin!(control.handle("release fp4"));
        assert!(poll_once(release.as_mut()).await.is_pending());
        tokio::time::advance(Duration::from_secs(observed_s - issued_s)).await;
        holder.await;
        let reply = release.await;

        let case = format!("issued at {issued_s}s, observed at {observed_s}s");
        assert_eq!(reply["released"], credited, "{case}");
        let cause = if credited { "released" } else { "hold_expired" };
        assert_eq!(reply["release_cause"], cause, "{case}");
        assert_eq!(reply["reached"], true, "{case}");
        assert_eq!(reply["op_id"], "op-4", "{case}");
        assert_eq!(reply["op_fence"], 4, "{case}");
        assert_eq!(reply["claim_name"], "asbx-claim-4", "{case}");
        assert_eq!(reply["held_ms"], observed_s * 1_000, "{case}");
        let resumed_at = reply["resumed_at_ms"].as_u64().unwrap();
        if credited {
            assert_eq!(reply["released_at_ms"], resumed_at, "{case}");
            assert_eq!(
                reply["released_mono_ms"], reply["resumed_mono_ms"],
                "{case}"
            );
        } else {
            assert_eq!(reply["released_at_ms"], Value::Null, "{case}");
            assert_eq!(reply["released_mono_ms"], Value::Null, "{case}");
        }
    }
}

fn released_holder(hold_id: u64) -> WarmPoolArrival {
    WarmPoolArrival {
        point: WarmPoolPoint::ReconcileBeforeProviderWrite,
        hold_id,
        op_id: Some(format!("op-{hold_id}")),
        op_fence: Some(hold_id),
        claim_name: None,
        claim_uid: None,
        sandbox_id: None,
        pool_id: Some("pool-5".into()),
        selectors: vec!["pool-5".into()],
        hold_ms: 5_000,
        reached_at_ms: 0,
        reached_mono_ms: 0,
        release_at_ms: 5_000,
    }
}

/// verdict.md:15 — `record-reconcile-stale` consumes exactly the release it
/// read, and only while it is unexpired: a probe that read a release later
/// replaced, or one that expired, never takes a successor kept under the
/// same arm id, which stays available for its own one invocation.
#[tokio::test(start_paused = true)]
async fn a_superseded_or_expired_release_never_consumes_its_successor() {
    let control = Control::new(leaked(), "am-0".into(), Some(POD_UID.into()), incarnation());

    control.keep_released("fp5", "pool-5", &released_holder(1));
    let superseded = control.released_arm("fp5").unwrap();
    control.keep_released("fp5", "pool-5", &released_holder(2));
    let successor = control.released_arm("fp5").unwrap();
    assert!(!control.consume_released(&superseded));
    assert!(control.consume_released(&successor));
    assert!(!control.consume_released(&successor));
    assert!(control.released_arm("fp5").is_none());

    control.keep_released("fp5", "pool-5", &released_holder(3));
    let expired = control.released_arm("fp5").unwrap();
    tokio::time::advance(Duration::from_secs(601)).await;
    assert!(control.released_arm("fp5").is_none());
    assert!(!control.consume_released(&expired));
    control.keep_released("fp5", "pool-5", &released_holder(4));
    let successor = control.released_arm("fp5").unwrap();
    assert!(!control.consume_released(&expired));
    assert!(control.consume_released(&successor));
}
