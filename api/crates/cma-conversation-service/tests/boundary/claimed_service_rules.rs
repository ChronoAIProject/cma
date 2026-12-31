#[test]
fn personal_execution_requires_an_undelegated_owner() {
    use cma_conversation_service::claimed_service_rules::rules::{
        admitted_claim, personal_claim, CallerSubject, ClaimAdmission, StoredActor, StoredOwner,
    };
    let caller = CallerSubject("owner");
    let owner = StoredOwner::Person("owner");
    let direct = StoredActor::Human("owner");
    assert!(personal_claim(caller, owner, direct, None::<&u64>));
    assert!(personal_claim(
        caller,
        owner,
        StoredActor::Api {
            subject: "owner",
            delegation: None
        },
        None::<&u64>
    ));
    assert!(!personal_claim(caller, owner, direct, Some(&3)));
    assert!(!personal_claim(
        caller,
        StoredOwner::Organization,
        direct,
        None::<&u64>
    ));
    assert!(!personal_claim(
        caller,
        StoredOwner::Person("other"),
        direct,
        None::<&u64>
    ));
    for actor in [
        StoredActor::Human("other"),
        StoredActor::Api {
            subject: "owner",
            delegation: Some("delegated"),
        },
        StoredActor::Trigger,
        StoredActor::Channel,
    ] {
        assert!(!personal_claim(caller, owner, actor, None::<&u64>));
    }
    assert!(admitted_claim(Ok::<_, u8>(&3u64), Some(&8u32)) == ClaimAdmission::Conflict);
    assert!(admitted_claim(Err::<&u64, _>(1u8), None::<&u32>) == ClaimAdmission::Conflict);
    assert!(admitted_claim(Ok::<_, u8>(&3u64), None::<&u32>) == ClaimAdmission::Execute(&3u64));
}

#[test]
fn deferred_claim_refuses_corruption_before_existing_dispatch() {
    use cma_conversation_service::claimed_service_rules::rules::{
        deferred_claim, DeferredClaimRefusal,
    };
    use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;

    assert_eq!(
        deferred_claim(Err(7), Some(&12), AgentResponseStatus::Failed),
        Err(DeferredClaimRefusal::Corrupt),
    );
    assert_eq!(
        deferred_claim(Ok::<_, u8>(()), Some(&12), AgentResponseStatus::Queued),
        Err(DeferredClaimRefusal::Conflict),
    );
    for status in [
        AgentResponseStatus::Completed,
        AgentResponseStatus::Failed,
        AgentResponseStatus::Cancelled,
    ] {
        assert_eq!(
            deferred_claim(Ok::<_, u8>(()), None::<&u64>, status),
            Err(DeferredClaimRefusal::Conflict),
        );
    }
    for status in [
        AgentResponseStatus::Queued,
        AgentResponseStatus::InProgress,
        AgentResponseStatus::WaitingAction,
    ] {
        assert_eq!(deferred_claim(Ok::<_, u8>(()), None::<&u64>, status), Ok(()));
    }
}
