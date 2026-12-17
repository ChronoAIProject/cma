use super::*;
use crate::turns::routed::test_support::{supported, Setup};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn fresh_claim_has_no_read_and_conflicting_claims_keep_exact_ownership() {
    let setup = Setup::new(supported()).await;
    let journal = setup.journal();
    let target = setup.target();
    let first = journal
        .claim(&setup.plan, target, "same-worker")
        .await
        .unwrap();
    assert_eq!(
        setup
            .server
            .memory
            .interaction_reads
            .lock()
            .unwrap()
            .get(&target.id),
        None
    );
    assert_eq!(first.state.ownership.epoch, 1);
    assert!(matches!(
        journal.claim(&setup.plan, target, "same-worker").await,
        Err(ExecutionError::Busy)
    ));
    journal.guard(&first).await.unwrap();
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
    let next = journal
        .claim(&setup.plan, target, "successor")
        .await
        .unwrap();
    assert_eq!(next.state.ownership.epoch, 2);
    assert_ne!(first.state.ownership.claim, next.state.ownership.claim);
    assert_eq!(journal.guard(&first).await, Err(ExecutionError::LostLease));
    journal.guard(&next).await.unwrap();
}

#[tokio::test]
async fn concurrent_fresh_claims_have_only_one_winner() {
    let setup = Setup::new(supported()).await;
    setup.server.synchronize_next_two_writes();
    let (one, two) = tokio::join!(
        setup.journal().claim(&setup.plan, setup.target(), "one"),
        setup.journal().claim(&setup.plan, setup.target(), "two"),
    );
    let winner = match (one, two) {
        (Ok(lease), Err(ExecutionError::Busy)) | (Err(ExecutionError::Busy), Ok(lease)) => lease,
        _ => panic!("one insert wins and the conflicting claimant observes its live lease"),
    };
    setup.journal().guard(&winner).await.unwrap();
}

#[tokio::test]
async fn uncertain_insert_requires_exact_readback_and_corrupt_conflicts_are_rejected() {
    for lose_read in [false, true] {
        let setup = Setup::new(supported()).await;
        setup
            .server
            .fault(setup.target().id.clone(), true, lose_read);
        let result = setup
            .journal()
            .claim(&setup.plan, setup.target(), "worker")
            .await;
        if lose_read {
            assert!(matches!(result, Err(ExecutionError::Uncertain)));
        } else {
            setup.journal().guard(&result.unwrap()).await.unwrap();
        }
    }
    let setup = Setup::new(supported()).await;
    setup
        .journal()
        .claim(&setup.plan, setup.target(), "worker")
        .await
        .unwrap();
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .get_mut(&setup.target().id)
        .unwrap()
        .blob[0] ^= 1;
    assert!(matches!(
        setup
            .journal()
            .claim(&setup.plan, setup.target(), "other")
            .await,
        Err(ExecutionError::Corrupt)
    ));
}
