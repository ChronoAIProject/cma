use cma_sandbox_ops::home_retirement::{combine_retirement_cleanup, native_retirement_cleanup};
use cma_sandbox_ops::home_retirement_rules::{
    canary_pool_matches, cleanup_claim_matches, cleanup_member_matches, cleanup_plan_committed,
    grouped_home_release,
};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
    NativePoolMember, NativePoolPodPolicy, NativePoolSpec,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    RuntimeImage,
};
use std::collections::BTreeMap;

pub(super) fn attachment() -> HomeVolumeAttachment {
    let request = HomeVolumeRequest {
        volume_id: "home".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "storage".into(),
            capacity_gib: 16,
            template_name: String::new(),
            template_generation: String::new(),
        },
        scope: None,
    };
    let claim = NativePoolClaim {
        request: NativePoolClaimRequest {
            pool: NativePoolBinding {
                spec: NativePoolSpec {
                    cold_canary: false,
                    generation: 0,
                    image: RuntimeImage {
                        uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                        labels: BTreeMap::from([
                            (layer3_adapter::RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                            ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                            ("dev.chrono.cma.home-layout".into(), "2".into()),
                        ]),
                    },
                    cpu_millis: 1_000,
                    memory_mib: 2_048,
                    home: request.policy.clone(),
                },
                pod_policy: NativePoolPodPolicy {
                    runtime_class: None,
                    service_account: "runtime".into(),
                    image_pull_secrets: vec![],
                    template_network_policy: None,
                    fs_group_change_policy: None,
                },
                name: "pool".into(),
                uid: "pool-uid".into(),
                template_name: "template".into(),
                template_uid: "template-uid".into(),
                config_sha256: "a".repeat(64),
            },
            home: request.clone(),
            runtime_generation: 1,
        },
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "7".into(),
        sandbox_name: Some("member".into()),
    };
    HomeVolumeAttachment {
        receipt: HomeVolumeReceipt {
            native_authority: Some(Box::new(NativePoolHomeOrigin {
                claim,
                sandbox_uid: "member-uid".into(),
                pvc_uid: "pvc-uid".into(),
            })),
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "home-member".into(),
            storage_generation: "pvc-uid".into(),
        },
        request,
    }
}

#[test]
fn cleanup_claim_matches_rule() {
    assert!(cleanup_claim_matches(
        "claim",
        "uid",
        None,
        "claim",
        "uid",
        Some("member")
    ));
    assert!(cleanup_claim_matches(
        "claim",
        "uid",
        Some("member"),
        "claim",
        "uid",
        Some("member")
    ));
    assert!(!cleanup_claim_matches(
        "claim",
        "uid",
        Some("member"),
        "claim",
        "uid",
        None
    ));
    assert!(!cleanup_claim_matches(
        "claim",
        "uid",
        None,
        "claim",
        "foreign",
        Some("member")
    ));
    assert!(!cleanup_claim_matches(
        "claim",
        "uid",
        Some("member"),
        "claim",
        "uid",
        Some("replacement")
    ));
}

#[test]
fn cleanup_member_matches_rule() {
    assert!(cleanup_member_matches("uid", None, "uid", Some("pvc")));
    assert!(cleanup_member_matches(
        "uid",
        Some("pvc"),
        "uid",
        Some("pvc")
    ));
    assert!(!cleanup_member_matches("uid", Some("pvc"), "uid", None));
    assert!(!cleanup_member_matches(
        "uid",
        Some("pvc"),
        "uid",
        Some("replacement")
    ));
    assert!(!cleanup_member_matches("uid", None, "foreign", Some("pvc")));
}

#[test]
fn grouped_home_release_rule() {
    assert!(!grouped_home_release(0, false));
    assert!(!grouped_home_release(1, false));
    assert!(grouped_home_release(1, true));
    assert!(grouped_home_release(2, false));
    assert!(grouped_home_release(2, true));
}

#[test]
fn cleanup_keeps_original_claim_and_member() {
    let mut home = attachment();
    let cleanup = native_retirement_cleanup(&home).unwrap();
    let original = home.receipt.native_authority.as_ref().unwrap();
    assert_eq!(cleanup.request, original.claim.request);
    assert_eq!(cleanup.claim.as_ref(), Some(&original.claim));
    assert_eq!(
        cleanup.members,
        vec![NativePoolMember {
            name: "member".into(),
            uid: "member-uid".into(),
            pvc_uid: Some("pvc-uid".into()),
        }]
    );
    home.receipt.native_authority = None;
    assert!(native_retirement_cleanup(&home).is_err());
}

#[test]
fn combine_refuses_replaced_authority() {
    let home = attachment();
    let original = native_retirement_cleanup(&home).unwrap();
    let mut pending = original.clone();
    pending.claim.as_mut().unwrap().sandbox_name = None;
    pending.members[0].pvc_uid = None;
    assert_eq!(
        combine_retirement_cleanup(&home, &pending).unwrap(),
        original
    );

    let mut different = pending.clone();
    different.claim.as_mut().unwrap().uid = "replacement".into();
    assert!(combine_retirement_cleanup(&home, &different).is_err());
    let mut different = pending.clone();
    different.members[0].uid = "replacement".into();
    assert!(combine_retirement_cleanup(&home, &different).is_err());
    let mut different = pending.clone();
    different.members[0].pvc_uid = Some("replacement".into());
    assert!(combine_retirement_cleanup(&home, &different).is_err());
    pending.members.push(NativePoolMember {
        name: "other-recorded-member".into(),
        uid: "other-member-uid".into(),
        pvc_uid: None,
    });
    let combined = combine_retirement_cleanup(&home, &pending).unwrap();
    assert_eq!(combined.members[0], original.members[0]);
    assert_eq!(combined.members[1], pending.members[1]);
}

#[test]
fn canary_pool_matches_rule() {
    assert!(canary_pool_matches(None));
    assert!(canary_pool_matches(Some(Some((true, true)))));
    assert!(!canary_pool_matches(Some(None)));
    assert!(!canary_pool_matches(Some(Some((false, true)))));
    assert!(!canary_pool_matches(Some(Some((true, false)))));
}

#[test]
fn cleanup_plan_committed_rule() {
    assert!(cleanup_plan_committed(Some(true)));
    assert!(!cleanup_plan_committed(Some(false)));
    assert!(!cleanup_plan_committed(None));
}
