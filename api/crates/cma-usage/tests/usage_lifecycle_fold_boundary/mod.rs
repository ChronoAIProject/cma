use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    sandbox_metrics::Status,
    sandbox_usage::{Observation, UsageError, UsageEventKind},
    usage_lifecycle_fold::usage_lifecycle_fold,
    usage_persistence::UsageSourceEvent,
};

#[test]
fn lifecycle_fold_preserves_every_source_and_refuses_a_bad_second_timestamp() {
    let id = SandboxId("sbx_fixture".into());
    let owner = SubjectId::new("owner-fixture");
    let sandbox = Observation {
        id: &id,
        owner: &owner,
        name: "fixture",
        status: Status::Active,
        created_at: "2023-11-14T22:13:20Z",
        revision: 4,
        has_runtime: true,
        cpu_millis: 250,
        memory_mib: 512,
        home: None,
    };
    let first = UsageSourceEvent {
        seq: 1,
        at: sandbox.created_at,
    };
    let second = UsageSourceEvent {
        seq: 2,
        at: "2023-11-14T22:13:25Z",
    };
    let emitted = usage_lifecycle_fold(None, &sandbox, &[first, second], None).unwrap();
    assert_eq!(emitted.len(), 2);
    assert_eq!(emitted[0].1.kind, UsageEventKind::Created);
    assert_eq!(emitted[0].0.source_seq, 1);
    assert_eq!(emitted[1].0.source_seq, 2);
    assert_eq!(emitted[1].0.revision, 2);
    assert_eq!(emitted[1].1.started_at, 1_700_000_000);
    assert_eq!(emitted[1].1.ended_at, 1_700_000_005);
    assert_eq!(emitted[1].1.quantity.cpu_millis_seconds, 1_250);

    let malformed = UsageSourceEvent {
        seq: 2,
        at: "1970-01-01T00:00:00Z",
    };
    assert_eq!(
        usage_lifecycle_fold(None, &sandbox, &[first, malformed], None),
        Err(UsageError::InvalidTime),
    );
    assert!(usage_lifecycle_fold(None, &sandbox, &[], None).unwrap().is_empty());
}
