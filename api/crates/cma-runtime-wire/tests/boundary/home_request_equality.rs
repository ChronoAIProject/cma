use cma_runtime_wire::agent_sandbox::pool::{claim::NativePoolClaim, home_origin::NativePoolHomeOrigin};
use cma_runtime_wire::home_request_equality::{
    same_native_pool_claim, same_snapshot_request, same_volume_receipt, same_volume_request, RetainedHomeRequest,
};
use cma_runtime_wire::home_snapshot::HomeSnapshotRequest;
use cma_runtime_wire::home_volume::{
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    HomeVolumeScope,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FixtureProvider {
    generation: u64,
    slots: Vec<String>,
}

impl RetainedHomeRequest for FixtureProvider {
    fn matches_retained_request(&self, other: &Self) -> bool {
        self == other
    }
}

fn original() -> HomeSnapshotRequest<FixtureProvider> {
    HomeSnapshotRequest {
        capture_id: "capture".into(),
        epoch: 9,
        snapshot_class: "capture-class".into(),
        home: HomeVolumeAttachment {
            request: HomeVolumeRequest {
                volume_id: "home".into(),
                sandbox_id: "sb".into(),
                policy: HomeVolumePolicy {
                    mode: HomeVolumeMode::NativeVctFullHomeV2,
                    storage_class: "sc".into(),
                    capacity_gib: 30,
                    template_name: "template".into(),
                    template_generation: "005".into(),
                },
                scope: Some(serde_json::from_str::<HomeVolumeScope>("\"scope\"").unwrap()),
            },
            receipt: HomeVolumeReceipt {
                native_authority: Some(Box::new(NativePoolHomeOrigin {
                    claim: NativePoolClaim {
                        request: FixtureProvider {
                            generation: 4,
                            slots: vec!["a".into(), "b".into()],
                        },
                        name: "claim".into(),
                        uid: "claim-uid".into(),
                        resource_version: "003".into(),
                        sandbox_name: Some("assigned-sb".into()),
                    },
                    sandbox_uid: "retained-sb".into(),
                    pvc_uid: "retained-pvc".into(),
                })),
                volume_id: "home-receipt".into(),
                request_sha256: "a".repeat(64),
                storage_reference: "storage".into(),
                storage_generation: "002".into(),
            },
        },
    }
}

#[test]
fn keeps_provider_and_every_retained_identity_field() {
    let prior = original();
    let current = prior.clone();
    assert!(same_snapshot_request(&prior, &current));
    assert_eq!(prior.home.request.scope.as_ref().unwrap().as_str(), "scope");

    assert!(same_volume_request(&prior.home.request, &current.home.request));
    assert!(same_volume_receipt(&prior.home.receipt, &current.home.receipt));
    let fixture = serde_json::to_value(&prior).unwrap();
    for (pointer, replacement) in [
        ("/capture_id", serde_json::json!("capture-other")),
        ("/epoch", serde_json::json!(10)),
        ("/snapshot_class", serde_json::json!("other")),
        ("/home/request/volume_id", serde_json::json!("other")),
        ("/home/request/sandbox_id", serde_json::json!("other")),
        ("/home/request/policy/mode", serde_json::json!("native_vct_empty_v1")),
        ("/home/request/policy/storage_class", serde_json::json!("other")),
        ("/home/request/policy/capacity_gib", serde_json::json!(31)),
        ("/home/request/policy/template_name", serde_json::json!("other")),
        ("/home/request/policy/template_generation", serde_json::json!("5")),
        ("/home/request/scope", serde_json::json!("other")),
        ("/home/receipt/volume_id", serde_json::json!("other")),
        ("/home/receipt/request_sha256", serde_json::json!("b".repeat(64))),
        ("/home/receipt/storage_reference", serde_json::json!("other")),
        ("/home/receipt/storage_generation", serde_json::json!("2")),
        ("/home/receipt/native_authority/sandbox_uid", serde_json::json!("other")),
        ("/home/receipt/native_authority/pvc_uid", serde_json::json!("other")),
        ("/home/receipt/native_authority/claim/name", serde_json::json!("other")),
        ("/home/receipt/native_authority/claim/uid", serde_json::json!("other")),
        ("/home/receipt/native_authority/claim/resource_version", serde_json::json!("3")),
        ("/home/receipt/native_authority/claim/sandbox_name", serde_json::json!("")),
        ("/home/receipt/native_authority/claim/request/generation", serde_json::json!(5)),
        ("/home/receipt/native_authority/claim/request/slots", serde_json::json!(["b", "a"])),
        ("/home/receipt/native_authority", serde_json::Value::Null),
        ("/home/request/scope", serde_json::Value::Null),
    ] {
        let mut altered = fixture.clone();
        *altered.pointer_mut(pointer).unwrap() = replacement;
        let changed: HomeSnapshotRequest<FixtureProvider> = serde_json::from_value(altered).unwrap();
        assert_eq!(
            same_volume_request(&prior.home.request, &changed.home.request),
            !pointer.starts_with("/home/request/"),
            "{pointer}"
        );
        assert_eq!(
            same_volume_receipt(&prior.home.receipt, &changed.home.receipt),
            !pointer.starts_with("/home/receipt/"),
            "{pointer}"
        );
        if let Some(changed_origin) = &changed.home.receipt.native_authority {
            let original_claim = &prior.home.receipt.native_authority.as_ref().unwrap().claim;
            assert_eq!(
                same_native_pool_claim(original_claim, &changed_origin.claim),
                !pointer.starts_with("/home/receipt/native_authority/claim/"),
                "{pointer}"
            );
        }
        assert!(!same_snapshot_request(&prior, &changed), "{pointer}");
        assert!(!same_snapshot_request(&changed, &prior), "{pointer}");
    }
    let mut unassigned = prior.home.receipt.native_authority.as_ref().unwrap().claim.clone();
    let mut empty_name = unassigned.clone();
    unassigned.sandbox_name = None;
    empty_name.sandbox_name = Some(String::new());
    assert!(same_native_pool_claim(&unassigned, &unassigned));
    assert!(!same_native_pool_claim(&unassigned, &empty_name));
    assert!(!same_native_pool_claim(&empty_name, &unassigned));

    let mut legacy = original();
    legacy.home.receipt.native_authority = None;
    legacy.home.request.scope = None;
    assert!(same_volume_request(&legacy.home.request, &legacy.home.request));
    assert!(same_volume_receipt(&legacy.home.receipt, &legacy.home.receipt));
    assert!(same_snapshot_request(&legacy, &legacy.clone()));
}
