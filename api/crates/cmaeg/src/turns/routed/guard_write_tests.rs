use super::*;
use crate::turns::routed::{
    test_support::{supported, Setup},
    Phase,
};

#[tokio::test]
async fn confirmed_state_writes_seed_exact_bytes_without_authorizing_stale_clones() {
    for lost_acknowledgement in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup.prepared().await;
        let stale = lease.clone();
        if lost_acknowledgement {
            setup.server.fault(setup.target().id.clone(), true, false);
        }
        setup
            .journal()
            .transition(&mut lease, Phase::Starting)
            .await
            .unwrap();
        {
            let proof = lease.verified.lock().unwrap();
            let proof = proof.as_ref().expect("confirmed write seeds verification");
            assert_eq!(proof.state, lease.state);
            assert_eq!(
                proof.blob,
                setup.server.memory.rows.lock().unwrap()[&setup.target().id].blob
            );
            assert!(Arc::ptr_eq(&proof.keys, &setup.journal().keys));
        }
        assert_eq!(
            setup.journal().guard(&stale).await,
            Err(ExecutionError::LostLease)
        );
        setup.journal().guard(&lease).await.unwrap();
    }
}

#[tokio::test]
async fn unconfirmed_state_writes_never_publish_a_new_verified_generation() {
    for stored in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup.prepared().await;
        let before = lease.state.clone();
        setup
            .server
            .fault(setup.target().id.clone(), stored, stored);
        let result = setup
            .journal()
            .transition(&mut lease, Phase::Starting)
            .await;
        assert_eq!(
            result,
            Err(if stored {
                ExecutionError::Uncertain
            } else {
                ExecutionError::LostLease
            })
        );
        assert_eq!(lease.state, before);
        assert_eq!(
            lease.verified.lock().unwrap().as_ref().unwrap().state,
            before
        );
        if stored {
            assert_eq!(
                setup.journal().guard(&lease).await,
                Err(ExecutionError::LostLease)
            );
        } else {
            setup.journal().guard(&lease).await.unwrap();
        }
    }
}
