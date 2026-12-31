use cma_runtime_wire::wire::{v4::MutationRefusal, FencedReceipt};
use cma_sandbox_adapter::guarded_close_telemetry::{decode_guarded_mutation, GuardedMutationTrace};
use cma_sandbox_adapter::guarded_mutation_policy::{
    guarded_mutation_fence_allowed, guarded_mutation_status, GuardedFence, GuardedStatus,
};
use http::StatusCode;
use std::{
    io,
    sync::{Arc, Mutex},
};

#[test]
fn guarded_mutation_status_has_exact_http_edges() {
    use GuardedStatus::{CheckReceipt, CheckStaleFence, Reject, Unavailable};
    for (status, expected) in [
        (199, Reject),
        (200, CheckReceipt),
        (299, CheckReceipt),
        (300, Reject),
        (408, Reject),
        (409, CheckStaleFence),
        (410, Reject),
        (428, Reject),
        (429, Unavailable),
        (430, Reject),
        (499, Reject),
        (500, Unavailable),
        (599, Unavailable),
        (600, Reject),
    ] {
        assert_eq!(guarded_mutation_status(status), expected);
    }
}

#[test]
fn guarded_mutation_fence_keeps_reply_kinds_distinct() {
    assert!(!guarded_mutation_fence_allowed(3, GuardedFence::Stale(2)));
    assert!(!guarded_mutation_fence_allowed(3, GuardedFence::Stale(3)));
    assert!(guarded_mutation_fence_allowed(3, GuardedFence::Stale(4)));
    assert!(!guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(2)
    ));
    assert!(guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(3)
    ));
    assert!(!guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(4)
    ));
    assert!(!guarded_mutation_fence_allowed(
        u64::MAX,
        GuardedFence::Stale(u64::MAX)
    ));
}

struct TraceWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for TraceWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type Reply = Result<Result<FencedReceipt<String>, MutationRefusal>, &'static str>;

fn observe(status: StatusCode, body: &[u8]) -> (Reply, String) {
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || TraceWriter(sink.clone()))
        .finish();
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let result = tracing::subscriber::with_default(subscriber, || {
        decode_guarded_mutation(
            GuardedMutationTrace {
                operation: "fixture_restart",
                rt_op_id: "fixture-operation-ref",
                request_fence: 7,
                sandbox_id: Some("fixture-sandbox-ref"),
                runtime_pod_uid: Some("fixture-pod"),
            },
            status,
            body,
            |receipt: &String| {
                if receipt == "fixture payload" {
                    Ok(())
                } else {
                    Err("identity")
                }
            },
            || "invalid",
            |_| "unavailable",
        )
    });
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    (result, log)
}

#[test]
fn guarded_adapter_receipt_emits_only_safe_fields() {
    let receipt = FencedReceipt::new(7, String::from("fixture payload"));
    let (result, log) = observe(StatusCode::OK, &serde_json::to_vec(&receipt).unwrap());
    assert_eq!(result, Ok(Ok(receipt)));
    assert_eq!(log.lines().count(), 1, "{log}");
    for field in [
        "operation=\"fixture_restart\"",
        "outcome=\"acknowledged\"",
        "request_fence=7",
        "response_fence=7",
        "rt_op_id_sha256=93c94d3f21fbef870cab59e0a505b73f9a7464e792f8dffdfd57153f9a01a271",
        "83bebbd44343512c2bb0961057bbd80aa18f89af64953485fa7ca1f54843e987",
        "runtime_pod_uid=\"fixture-pod\"",
    ] {
        assert!(log.contains(field), "missing {field} in {log}");
    }
    for value in [
        "fixture-operation-ref",
        "fixture-sandbox-ref",
        "fixture payload",
    ] {
        assert!(!log.contains(value), "{log}");
    }
}

#[test]
fn guarded_adapter_refusals_emit_no_decision() {
    let good_body = serde_json::to_vec(&FencedReceipt::new(7, "fixture payload")).unwrap();
    let wrong_fence = serde_json::to_vec(&FencedReceipt::new(6, "fixture payload")).unwrap();
    let wrong_identity = serde_json::to_vec(&FencedReceipt::new(7, "different payload")).unwrap();
    let stale_without_advance =
        serde_json::to_vec(&MutationRefusal::StaleFence { current_fence: 7 }).unwrap();
    for (status, body, expected) in [
        (StatusCode::OK, wrong_fence.as_slice(), "invalid"),
        (StatusCode::OK, wrong_identity.as_slice(), "identity"),
        (
            StatusCode::CONFLICT,
            stale_without_advance.as_slice(),
            "invalid",
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            good_body.as_slice(),
            "unavailable",
        ),
    ] {
        let (result, log) = observe(status, body);
        assert_eq!(result, Err(expected));
        assert!(log.is_empty(), "{log}");
    }
}
