use cma_sandbox_contract::native_pool::{CleanupRequest, NativePoolCleanup, NativePoolMember};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Request(u64);

impl CleanupRequest for Request {
    type Error = &'static str;
    fn validate_request(&self) -> Result<(), Self::Error> {
        if self.0 == 0 {
            Err("request")
        } else {
            Ok(())
        }
    }
    fn authority_fields(&self) -> Vec<cma_sandbox_contract::native_authority::ClaimField<'_>> {
        vec![cma_sandbox_contract::native_authority::ClaimField::Number(
            self.0,
        )]
    }

    fn rejected(detail: &'static str) -> Self::Error {
        detail
    }
}

#[test]
fn cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names() {
    const RECEIPT: &[u8] = br#"{"request":3,"claim":{"request":3,"name":"claim","uid":"u","resource_version":"003","sandbox_name":null},"members":[{"name":"pod","uid":"id"}]}"#;
    let mut plan: NativePoolCleanup<Request> = serde_json::from_slice(RECEIPT).unwrap();
    assert_eq!(serde_json::to_vec(&plan).unwrap(), RECEIPT);
    let mut unknown_cleanup: serde_json::Value = serde_json::from_slice(RECEIPT).unwrap();
    unknown_cleanup["future_field"] = serde_json::json!(true);
    assert!(serde_json::from_value::<NativePoolCleanup<Request>>(unknown_cleanup).is_err());
    let mut unknown_member: serde_json::Value = serde_json::from_slice(RECEIPT).unwrap();
    unknown_member["members"][0]["future_field"] = serde_json::json!(true);
    assert!(serde_json::from_value::<NativePoolCleanup<Request>>(unknown_member).is_err());
    assert_eq!(plan.validate(), Ok(()));
    let invalid = Err("native cleanup authority is invalid");
    plan.members.push(plan.members[0].clone());
    assert_eq!(plan.validate(), Err("native cleanup repeats a member name"));
    plan.claim.as_mut().unwrap().request = Request(4);
    assert_eq!(plan.validate(), invalid);
    plan.claim.as_mut().unwrap().request = Request(3);
    plan.members[1].pvc_uid = Some("BAD".into());
    assert_eq!(plan.validate(), invalid);
    plan.request = Request(0);
    assert_eq!(plan.validate(), Err("request"));
    plan.request = Request(3);
    plan.members = (0..16)
        .map(|i| NativePoolMember::new(format!("pod-{i}"), "uid".into(), None))
        .collect();
    assert_eq!(plan.validate(), Ok(()));
    plan.members
        .push(NativePoolMember::new("pod-16".into(), "uid".into(), None));
    assert_eq!(plan.validate(), invalid);
    plan.members.clear();
    plan.claim.as_mut().unwrap().request = Request(4);
    assert_eq!(plan.validate(), invalid);
    plan.claim = None;
    assert_eq!(plan.validate(), Ok(()));
    plan.members
        .push(NativePoolMember::new("pod".into(), "id".into(), None));
    assert_eq!(plan.validate(), invalid);
}

#[test]
fn changing_the_uid_never_distinguishes_a_repeated_name() {
    use cma_sandbox_contract::native_pool::{unique_member_names, valid_cleanup_member};
    let first = NativePoolMember::new("member".into(), "uid-a".into(), None);
    let second = NativePoolMember::new("member".into(), "uid-b".into(), Some("pvc".into()));
    assert!(valid_cleanup_member(&first));
    assert!(valid_cleanup_member(&second));
    assert!(!unique_member_names(&[first, second]));
}

#[test]
fn claim_identity_preserves_boundaries_and_order() {
    use cma_sandbox_contract::native_authority::{
        claim_requests_agree, same_claim_fields, ClaimField::*,
    };
    let fields = [Present, Count(2), Text("x"), Text("y"), Number(1)];
    assert!(claim_requests_agree(None, &fields));
    assert!(claim_requests_agree(Some(&fields), &fields));
    assert!(!same_claim_fields(&fields, &fields[..4]));
    assert!(!same_claim_fields(
        &fields,
        &[Present, Count(2), Text("y"), Text("x"), Number(1)]
    ));
    assert!(!same_claim_fields(&[Absent], &[Present, Count(0)]));
    assert!(!same_claim_fields(&[Absent, Present], &[Present, Absent]));
    assert!(!same_claim_fields(&[Count(0)], &[Count(1)]));
    assert!(!same_claim_fields(&[Number(2)], &[Number(3)]));
    assert!(!same_claim_fields(&[Text("443")], &[Signed(443)]));
    assert!(!same_claim_fields(&[Text("port")], &[Text("port ")]));
    assert!(!same_claim_fields(&[Signed(1)], &[Number(1)]));
    assert!(!same_claim_fields(&[Flag(false)], &[Flag(true)]));
}

#[test]
fn native_claim_reuses_only_the_exact_home_and_provider_labels() {
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
    use cma_sandbox_contract::native_pool::{native_claim_authority_valid, NativeClaimAuthority};

    let home = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let digest = "a".repeat(64);
    let exact = NativeClaimAuthority {
        generation: 7,
        home: &home,
        template_home: &home,
        digest: &digest,
        service_account: "service",
        runtime_class: Some("sandboxed"),
        pull_secrets: &["pinned-secret"],
        provider_names: &["pool", "pool-uid", "template", "template-uid"],
    };
    assert!(native_claim_authority_valid(exact));
    let wrong_home = HomeVolumePolicy {
        capacity_gib: 65,
        ..home.clone()
    };
    for foreign in [
        NativeClaimAuthority {
            generation: 0,
            ..exact
        },
        NativeClaimAuthority {
            home: &wrong_home,
            ..exact
        },
        NativeClaimAuthority {
            digest: "invalid",
            ..exact
        },
        NativeClaimAuthority {
            service_account: "*",
            ..exact
        },
        NativeClaimAuthority {
            runtime_class: Some("*"),
            ..exact
        },
        NativeClaimAuthority {
            pull_secrets: &["valid", "*"],
            ..exact
        },
        NativeClaimAuthority {
            provider_names: &["valid", "*"],
            ..exact
        },
    ] {
        assert!(!native_claim_authority_valid(foreign));
    }
}

#[test]
fn native_pool_shape_qualifies_before_encoding_and_pin() {
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
    use cma_sandbox_contract::native_pool::{
        native_pool_shape, NativePoolShape, NativePoolShapeStep::*,
    };
    let home = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let digest = "a".repeat(64);
    let image = format!("image@sha256:{digest}");
    let exact = NativePoolShape {
        cold_canary: true,
        home: &home,
        image: &image,
        layout: Some("2"),
        required_layout: "2",
        cpu_millis: 1000,
        memory_mib: 2048,
    };
    assert_eq!(
        native_pool_shape(
            NativePoolShape {
                layout: None,
                ..exact
            },
            None,
            None
        ),
        Refused("image does not support full /home initialization")
    );
    assert_eq!(native_pool_shape(exact, None, Some(None)), ReadEncoding);
    assert_eq!(
        native_pool_shape(exact, Some(None), Some(None)),
        Refused("invalid native pool configuration")
    );
    assert_eq!(
        native_pool_shape(exact, Some(Some(65_536)), None),
        ReadImagePin
    );
    assert_eq!(
        native_pool_shape(exact, Some(Some(65_537)), None),
        Refused("native pool configuration exceeds its bound")
    );
    assert_eq!(
        native_pool_shape(exact, Some(Some(65_536)), Some(None)),
        Refused("pool image must be pinned by digest")
    );
    let pin = Some(Some(("image", digest.as_str())));
    assert_eq!(native_pool_shape(exact, Some(Some(1)), pin), Accepted);
    assert_eq!(
        native_pool_shape(
            NativePoolShape {
                cpu_millis: 0,
                ..exact
            },
            Some(Some(1)),
            pin
        ),
        Refused("invalid native warm pool configuration")
    );
}

#[test]
fn recorded_contract_three_keeps_its_assignment_version() {
    use cma_sandbox_contract::native_pool::{native_pool_image, NativePoolImage::*};
    assert_eq!(
        native_pool_image(true, Some("3"), Some("1"), "4", "2"),
        Accepted
    );
    assert_eq!(
        native_pool_image(false, Some("3"), Some("1"), "4", "2"),
        ContractMismatch
    );
    assert_eq!(
        native_pool_image(true, Some("3"), Some("2"), "4", "2"),
        BootstrapMismatch("recorded image does not support runtime pool assignment")
    );
    assert_eq!(
        native_pool_image(true, Some("4"), Some("2"), "4", "2"),
        Accepted
    );
    assert_eq!(
        native_pool_image(true, Some("4"), Some("1"), "4", "2"),
        BootstrapMismatch("image does not support runtime pool assignment")
    );
}
