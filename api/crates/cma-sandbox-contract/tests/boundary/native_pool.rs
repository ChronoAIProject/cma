use cma_sandbox_contract::native_pool::{CleanupRequest, NativePoolCleanup, NativePoolMember};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Request(u64);

impl CleanupRequest for Request {
    type Error = &'static str;
    fn validate_request(&self) -> Result<(), Self::Error> {
        if self.0 == 0 { Err("request") } else { Ok(()) }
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
    assert_eq!(plan.validate(), Ok(()));
    let invalid = Err("native cleanup authority is invalid");
    plan.members.push(plan.members[0].clone());
    assert_eq!(plan.validate(), Err("native cleanup repeats a member name"));
    plan.members[1].pvc_uid = Some("BAD".into());
    assert_eq!(plan.validate(), invalid);
    plan.request = Request(0);
    assert_eq!(plan.validate(), Err("request"));
    plan.request = Request(3);
    plan.members = (0..16).map(|i| NativePoolMember::new(format!("pod-{i}"), "uid".into(), None)).collect();
    assert_eq!(plan.validate(), Ok(()));
    plan.members.push(NativePoolMember::new("pod-16".into(), "uid".into(), None));
    assert_eq!(plan.validate(), invalid);
    plan.members.clear();
    plan.claim.as_mut().unwrap().request = Request(4);
    assert_eq!(plan.validate(), invalid);
    plan.claim = None;
    assert_eq!(plan.validate(), Ok(()));
    plan.members.push(NativePoolMember::new("pod".into(), "id".into(), None));
    assert_eq!(plan.validate(), invalid);
}
