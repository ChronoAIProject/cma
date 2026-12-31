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
