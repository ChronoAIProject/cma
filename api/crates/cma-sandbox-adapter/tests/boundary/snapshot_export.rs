use cma_runtime_wire::{
    agent_sandbox::pool::home_origin::NativePoolHomeOrigin,
    home_snapshot_export::HomeSnapshotConversationIdentity,
    home_volume::HomeVolumeRequest,
};
use cma_sandbox_adapter::pool_model_records::{
    NativePoolBinding, NativePoolClaimAdmission, NativePoolClaimRequest,
};
use cma_sandbox_contract::error::{AdapterError, Result};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct DirectFixtureSpec;

impl NativePoolClaimAdmission<()> for DirectFixtureSpec {
    type Error = AdapterError;

    fn validate_claim(_: &NativePoolBinding<Self, ()>, _: &HomeVolumeRequest, _: u64) -> Result<()> {
        panic!("direct Home must not validate a native claim")
    }

    fn validate_home_origin(
        _: &NativePoolHomeOrigin<NativePoolClaimRequest<Self, ()>>,
        _: &str,
        _: &str,
        _: &HomeVolumeRequest,
    ) -> Result<()> {
        panic!("direct Home must not validate a native origin")
    }
}

type FixtureRequest = NativePoolClaimRequest<DirectFixtureSpec, ()>;
type HomeSnapshotRequest = cma_runtime_wire::home_snapshot::HomeSnapshotRequest<FixtureRequest>;
type HomeSnapshotExportRequest = cma_runtime_wire::home_snapshot_export::HomeSnapshotExportRequest<FixtureRequest>;

fn snapshot_request_fixture() -> HomeSnapshotRequest {
    use cma_runtime_wire::home_volume::{HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt};
    HomeSnapshotRequest {
        capture_id: "capture-é".into(),
        epoch: 0x0102_0304_0506_0708,
        home: HomeVolumeAttachment {
            request: HomeVolumeRequest {
                volume_id: "home-one".into(),
                sandbox_id: "sbx_one".into(),
                policy: HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "test-home".into(),
                    capacity_gib: 4,
                    template_name: "seed".into(),
                    template_generation: "seed-uid".into(),
                },
                scope: None,
            },
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: "home-one".into(),
                request_sha256: "2b309f645f5ad226edb8b520f6152d94a8e60b63156d2fac8a6e79dc7a588be6"
                    .into(),
                storage_reference: "disk-one".into(),
                storage_generation: "disk-uid".into(),
            },
        },
        snapshot_class: "snapshot-class".into(),
    }
}

#[test]
fn snapshot_export_clock_preserves_timestamp_and_refusal_order() {
    use cma_runtime_wire::home_snapshot::{HomeSnapshotObservation, HomeSnapshotReceipt};
    use cma_sandbox_contract::error::AdapterError;

    let mut request = HomeSnapshotExportRequest {
        snapshot: snapshot_request_fixture(),
        observation: HomeSnapshotObservation {
            receipt: HomeSnapshotReceipt {
                capture_id: "capture-é".into(),
                request_sha256: "917bf5e2f5866882e195f1896bb31ea3704c7664ed77194dfd5d37f597e8fea8"
                    .into(),
                snapshot_reference: "snapshot-one".into(),
                snapshot_generation: "snapshot-uid".into(),
            },
            captured_at: Some("1970-01-01T00:00:00Z".into()),
            ready: true,
        },
        runtime_generation: 1,
        conversations: vec![HomeSnapshotConversationIdentity {
            agent_id: "a".into(),
            conversation_id: "conversation-one".into(),
        }],
    };
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    assert_eq!(
        request.computed_sha256().unwrap(),
        "c364995ad00b77a15b2bbed86d7c7922817d331c0e58bce6afd1feb8354723cb",
    );
    request.observation.captured_at = Some("1970-01-01T01:00:00+01:00".into());
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    assert_eq!(
        request.computed_sha256().unwrap(),
        "7bcb910557fdca4acd0a7c2a8e1b6809b40d65df213537b6340c4df3f18fce82",
    );

    let export_refusal =
        AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into());
    request.observation.captured_at = Some("1969-12-31T23:59:59.999Z".into());
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    request.observation.captured_at = Some("1969-12-31T23:59:59Z".into());
    request.validate().unwrap();
    assert_eq!(
        request.capture_time_unix_seconds().unwrap_err(),
        export_refusal
    );
    request.observation.captured_at = Some("1970-01-01T00:00:00Z".into());
    request.runtime_generation = 0;
    assert_eq!(request.validate().unwrap_err(), export_refusal);
    request.runtime_generation = 1;
    request.observation.ready = false;
    assert_eq!(request.validate().unwrap_err(), export_refusal);
    request.observation.ready = true;
    for timestamp in [None, Some("unparsed".into())] {
        request.observation.captured_at = timestamp;
        assert_eq!(request.validate().unwrap_err(), export_refusal);
    }

    request.snapshot.home.receipt.request_sha256.clear();
    assert_eq!(
        request.capture_time_unix_seconds().unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into()),
    );
}


#[test]
fn snapshot_export_conversation_authority_is_bounded_and_ordered() {
    use cma_sandbox_contract::error::AdapterError;

    fn identity(
        agent_id: impl Into<String>,
        conversation_id: impl Into<String>,
    ) -> HomeSnapshotConversationIdentity {
        HomeSnapshotConversationIdentity {
            agent_id: agent_id.into(),
            conversation_id: conversation_id.into(),
        }
    }

    let validate = HomeSnapshotExportRequest::validate_conversations;
    validate(&[]).unwrap();
    validate(&[identity("A_0-.".repeat(12) + "A_0-", "é".repeat(128))]).unwrap();
    let refused =
        AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into());
    for pair in [
        identity("", "one"),
        identity("a".repeat(65), "one"),
        identity(".reserved", "one"),
        identity("café", "one"),
        identity("a", ""),
        identity("a", "é".repeat(128) + "a"),
        identity("a", "one\u{a0}"),
        identity("a", "on\u{85}e"),
    ] {
        assert_eq!(validate(&[pair]).unwrap_err(), refused);
    }
    let a = identity("a", "one");
    let b = identity("b", "two");
    validate(&[a.clone(), b.clone()]).unwrap();
    validate(&[identity("a", "second"), identity("a-", "first")]).unwrap();
    assert_eq!(
        validate(&[identity("a-", "first"), identity("a", "second")]).unwrap_err(),
        refused,
    );
    for pair in [
        [b, a.clone()],
        [a.clone(), identity("a", "two")],
        [a, identity("b", "one")],
    ] {
        assert_eq!(validate(&pair).unwrap_err(), refused);
    }
    validate(&[identity("a", "one"), identity("b", "two"), identity("c", "three")]).unwrap();
    assert_eq!(
        validate(&[identity("a", "one"), identity("b", "two"), identity("c", "one")]).unwrap_err(),
        refused,
    );
    let mut identities: Vec<_> = (0..256)
        .map(|index| identity(format!("a-{index:03}"), format!("conversation-{index:03}")))
        .collect();
    validate(&identities).unwrap();
    identities.push(identity("a-256", "conversation-256"));
    assert_eq!(validate(&identities).unwrap_err(), refused);
}
