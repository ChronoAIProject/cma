use cma_sandbox_adapter::hosted_attachment_ready::validated_retained_boundary;
use cma_sandbox_adapter::hosted_attachment_ready_policy::{
    pinned_ready_stream_matches, retained_ready_cursor,
};

#[test]
fn real_ready_decode_checks_stream_digest_and_all_cursor_edges() {
    let stream = uuid::Uuid::from_u128(19);
    let mut ready = serde_json::json!({"reattachedOutput": {
        "boundary": {"stream_id": stream, "acknowledged_through": 3, "first_retained": 4, "observed_through": 5},
        "acknowledgedPayloadSha256": "b".repeat(64),
    }});
    let check = |value: &serde_json::Value| {
        validated_retained_boundary(Some(&value.to_string()), Some(stream))
    };
    let first = check(&ready).unwrap().1;
    assert_eq!(
        retained_ready_cursor(stream.as_u128(), Some(stream.as_u128()), first),
        Some(3)
    );
    assert_eq!(
        retained_ready_cursor(stream.as_u128(), Some(20), first),
        None
    );
    assert!(pinned_ready_stream_matches(stream.as_u128(), 19));
    assert!(!pinned_ready_stream_matches(stream.as_u128(), 20));
    let good = ready.clone();
    for (path, value) in [
        (
            "/reattachedOutput/boundary/stream_id",
            serde_json::json!(uuid::Uuid::nil()),
        ),
        (
            "/reattachedOutput/boundary/acknowledged_through",
            serde_json::json!(u64::MAX),
        ),
        (
            "/reattachedOutput/boundary/first_retained",
            serde_json::json!(5),
        ),
        (
            "/reattachedOutput/boundary/observed_through",
            serde_json::json!(2),
        ),
        (
            "/reattachedOutput/acknowledgedPayloadSha256",
            serde_json::Value::Null,
        ),
    ] {
        ready = good.clone();
        *ready.pointer_mut(path).unwrap() = value;
        assert!(check(&ready).is_err(), "accepted {path}");
    }
    assert!(validated_retained_boundary(None, Some(stream)).is_err());
    assert!(validated_retained_boundary(Some(&"x".repeat(4_097)), Some(stream)).is_err());
}
