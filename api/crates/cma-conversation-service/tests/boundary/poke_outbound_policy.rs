use cma_conversation_service::poke_outbound_policy::poke_recent_wake;

#[test]
fn warm_pool_keeps_the_exact_recent_wake_deadline() {
    assert_eq!(poke_recent_wake(true, Some(192u64)), Ok(Some(192)));
    assert_eq!(poke_recent_wake(false, Some(192u64)), Err(()));
    assert_eq!(poke_recent_wake::<u64>(true, None), Ok(None));
    assert_eq!(poke_recent_wake::<u64>(false, None), Ok(None));
}
