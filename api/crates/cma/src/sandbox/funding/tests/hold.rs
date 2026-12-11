use std::sync::Mutex;

use layer2_core::sandbox::financial_admission::{
    hold::{
        DesiredHold, FundingControl, HoldAction, HoldIntent, HoldReason, HoldResult, HoldStanding,
    },
    RestrictionReason,
};

use super::sandbox;

#[derive(Default)]
struct RecordingControl(Mutex<Vec<HoldIntent>>);

#[async_trait::async_trait]
impl FundingControl for RecordingControl {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult {
        self.0.lock().unwrap().push(intent);
        HoldResult::Accepted {
            operation_id: "synthetic-operation".into(),
        }
    }
}

#[tokio::test]
async fn c6_handover_targets_the_current_runtime_and_preserves_retry_identity() {
    let mut sandbox = sandbox();
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    let owner = sandbox.owner.clone();
    let observation = HoldStanding {
        owner: &owner,
        account_ref: "synthetic-account",
        standing_revision: 42,
        policy_version: "synthetic-policy",
        valid_until_ms: 120_000,
        restriction: Some(RestrictionReason::BufferExceeded),
    };
    let intent = HoldIntent::for_observation(&sandbox, &observation).unwrap();
    assert_eq!(intent.desired, DesiredHold::Restricted);
    assert_eq!(intent.reason, HoldReason::BufferExceeded);
    assert!(intent.expired_lease(120_001).is_none());
    let port = RecordingControl::default();
    let restored: HoldIntent =
        serde_json::from_slice(&serde_json::to_vec(&intent).unwrap()).unwrap();
    for delivery in [intent.clone(), restored] {
        assert!(delivery.matches_runtime(&sandbox, &intent, 90_000));
        assert_eq!(delivery.identity(), intent.identity());
        assert!(matches!(
            port.reconcile_financial_hold(delivery).await,
            HoldResult::Accepted { .. }
        ));
    }
    assert_eq!(port.0.lock().unwrap().len(), 2);
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(2);
    assert!(!intent.matches_runtime(&sandbox, &intent, 90_000));
    sandbox.owner = layer2_core::SubjectId::new("another-owner");
    assert!(HoldIntent::for_observation(&sandbox, &observation).is_none());
}

#[test]
fn c6_handover_same_revision_refresh_supersedes_the_earlier_expiry() {
    let mut sandbox = sandbox();
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    let first = HoldStanding {
        owner: &sandbox.owner,
        account_ref: "synthetic-account",
        standing_revision: 42,
        policy_version: "synthetic-policy",
        valid_until_ms: 120_000,
        restriction: None,
    };
    let eligible = HoldIntent::for_observation(&sandbox, &first).unwrap();
    assert!(eligible.expired_lease(119_999).is_none());
    let expiry = eligible.expired_lease(120_000).unwrap();
    assert!(expiry.matches_runtime(&sandbox, &eligible, 120_000));
    assert!(!expiry.matches_runtime(&sandbox, &eligible, 119_999));
    assert!(!eligible.matches_runtime(&sandbox, &eligible, 120_000));
    assert_eq!(
        expiry.identity().unwrap().action,
        HoldAction::ExpireLease(120_000)
    );
    let second = HoldStanding {
        valid_until_ms: 125_000,
        ..first
    };
    let refreshed = HoldIntent::for_observation(&sandbox, &second).unwrap();
    assert_eq!(refreshed.identity(), eligible.identity());
    assert!(!expiry.matches_runtime(&sandbox, &refreshed, 120_000));
    assert!(refreshed.expired_lease(120_000).is_none());
}

#[test]
fn c6_handover_requires_the_suspended_generation_and_expected_revision() {
    let mut sandbox = sandbox();
    let owner = sandbox.owner.clone();
    let observation = HoldStanding {
        owner: &owner,
        account_ref: "synthetic-account",
        standing_revision: 42,
        policy_version: "synthetic-policy",
        valid_until_ms: 120_000,
        restriction: Some(RestrictionReason::ServiceLimit),
    };
    let mut suspended = sandbox.runtime.take().unwrap();
    suspended.provision_generation = None;
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(suspended));
    assert!(HoldIntent::for_observation(&sandbox, &observation).is_none());

    sandbox
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(1);
    assert!(HoldIntent::for_observation(&sandbox, &observation).is_none());

    sandbox
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    let intent = HoldIntent::for_observation(&sandbox, &observation).unwrap();
    assert_eq!(intent.reason, HoldReason::PolicyRestricted);
    assert!(intent.matches_runtime(&sandbox, &intent, 90_000));

    let mut wire = serde_json::to_value(&intent).unwrap();
    assert_eq!(wire["runtime_generation"], "2");
    assert_eq!(wire["standing_revision"], "42");
    assert_eq!(wire["valid_until_ms"], "120000");
    wire["runtime_generation"] = "02".into();
    assert!(serde_json::from_value::<HoldIntent>(wire).is_err());

    sandbox.revision += 1;
    assert!(!intent.matches_runtime(&sandbox, &intent, 90_000));
}
