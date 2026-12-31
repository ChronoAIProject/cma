use super::{project_media_access, resource_error, Error, MediaAccessObservation};
use layer2_core::{
    resource_access::{
        AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
    },
    sandbox::{agent_operation_test_support::test_agent, AgentStatus},
};

#[test]
fn media_access_projection_covers_every_original_refusal() {
    type Store = ResourceAccessStoreError;
    use MediaAccessObservation::*;

    let orphan = Box::new(test_agent(AgentStatus::Ready, None));
    let cases: [(ResourceAccessError, MediaAccessObservation); 19] = [
        (Store::Unavailable.into(), StoreUnavailable),
        (Store::Corrupt.into(), StoreCorrupt),
        (Store::Conflict.into(), StoreConflict),
        (MembershipError::Unavailable.into(), MembershipUnavailable),
        (
            AccessError::RevalidationRequired.into(),
            RevalidationRequired,
        ),
        (ResourceAccessError::AccountDeletionInProgress, Refused),
        (ResourceAccessError::OwnerAgentSandboxMissing, Refused),
        (AccessError::NotFound.into(), Refused),
        (AccessError::Forbidden.into(), Refused),
        (AccessError::UnsafeInteractiveShare.into(), Refused),
        (MembershipError::NotMember.into(), Refused),
        (MembershipError::InvalidEvidence.into(), Refused),
        (Store::ShareRecipientUnavailable.into(), Refused),
        (Store::NotFound.into(), Refused),
        (Store::AgentSandboxAbsent(orphan).into(), Refused),
        (Store::UnsafeInteractiveShare.into(), Refused),
        (Store::Capacity.into(), Refused),
        (Store::Invalid.into(), Refused),
        (Store::IdempotencyConflict.into(), Refused),
    ];
    for (error, expected) in cases {
        assert_eq!(project_media_access(error.clone()), expected, "{error:?}");
        match expected {
            Refused => assert!(matches!(resource_error(error), Error::Forbidden)),
            _ => assert!(matches!(resource_error(error), Error::Unavailable)),
        }
    }
}
