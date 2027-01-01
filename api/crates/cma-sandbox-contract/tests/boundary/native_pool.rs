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

impl cma_runtime_wire::home_request_equality::RetainedHomeRequest for Request {
    fn matches_retained_request(&self, other: &Self) -> bool {
        self == other
    }
}

#[test]
fn retained_cleanup_uses_both_requests_and_every_ordered_member() {
    use cma_sandbox_contract::native_pool::same_native_pool_cleanup;

    let original: NativePoolCleanup<Request> = serde_json::from_str(
        r#"{"request":4,"claim":{"request":7,"name":"claim","uid":"u","resource_version":"003","sandbox_name":null},"members":[{"name":"pod","uid":"id"},{"name":"second","uid":"id2","pvc_uid":"v"}]}"#,
    )
    .unwrap();
    assert!(same_native_pool_cleanup(&original, &original.clone()));
    let sample = serde_json::to_value(&original).unwrap();
    for (pointer, value) in [
        ("/request", serde_json::json!(7)),
        ("/claim/request", serde_json::json!(4)),
        ("/claim/resource_version", serde_json::json!("3")),
        ("/claim/sandbox_name", serde_json::json!("")),
        ("/claim", serde_json::Value::Null),
        ("/members/0/name", serde_json::json!("other")),
        ("/members/1/uid", serde_json::json!("id")),
        ("/members/1/pvc_uid", serde_json::Value::Null),
    ] {
        let mut fixture = sample.clone();
        *fixture.pointer_mut(pointer).unwrap() = value;
        let edited = serde_json::from_value(fixture).unwrap();
        assert!(!same_native_pool_cleanup(&original, &edited), "{pointer}");
        assert!(!same_native_pool_cleanup(&edited, &original), "{pointer}");
    }
    let mut changed = original.clone();
    changed.members.swap(0, 1);
    assert!(!same_native_pool_cleanup(&original, &changed));
    changed.members.pop();
    assert!(!same_native_pool_cleanup(&original, &changed));
    changed.claim = None;
    changed.members.clear();
    assert!(same_native_pool_cleanup(&changed, &changed.clone()));
    changed.members = vec![original.members[0].clone(); 17];
    let mut late = changed.clone();
    late.members[16].pvc_uid = Some("late".into());
    assert!(!same_native_pool_cleanup(&changed, &late));
}
