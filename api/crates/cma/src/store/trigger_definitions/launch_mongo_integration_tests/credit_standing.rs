use super::*;
use crate::store::MongoSandboxStore;
use cma_core_store::credit_standing::{
    CreditAdmission, CreditObservation, CreditPreflight, CreditRead, CreditStart, CreditStopTarget,
    OwnerCreditStanding,
};
use mongodb::{error::Result, ClientSession};
use std::sync::Mutex;

struct Standing {
    verdict: Mutex<CreditAdmission>,
    calls: Mutex<Vec<(&'static str, SubjectId)>>,
}

#[async_trait::async_trait]
impl OwnerCreditStanding for Standing {
    async fn preflight(&self, payer: &SubjectId, start: CreditStart) -> Result<CreditPreflight> {
        self.calls
            .lock()
            .unwrap()
            .push(("preflight", payer.clone()));
        assert_eq!(start, CreditStart::Ordinary);
        Ok(CreditPreflight {
            payer: payer.clone(),
            start,
            read: CreditRead::Cached,
        })
    }

    async fn read_admission_in_session(
        &self,
        _: &mut ClientSession,
        payer: &SubjectId,
        preflight: &CreditPreflight,
        _: u64,
    ) -> Result<CreditAdmission> {
        assert_eq!(payer, &preflight.payer);
        self.calls.lock().unwrap().push(("session", payer.clone()));
        Ok(*self.verdict.lock().unwrap())
    }

    async fn refresh_restriction(&self, _: &SubjectId) -> Result<Option<CreditObservation>> {
        panic!("Launch must not request stop authority")
    }

    async fn fence_credit_stop_in_session(
        &self,
        _: &mut ClientSession,
        _: &SubjectId,
        _: CreditObservation,
        _: &CreditStopTarget,
        _: u64,
    ) -> Result<bool> {
        panic!("Launch must not write standing")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn launch_replay_skips_standing_and_restricted_visitor_cannot_start() {
    let seed = seeded("launch_credit").await;
    let public = published(&seed, "credit").await;
    let original = launch(&public, 'a', 'b');
    let draft = admit_candidate(&seed, &public, original.clone()).await;
    let payer = SubjectId::new("visitor");
    assert_ne!(payer, public.owner);

    let sandbox_store = Arc::new(
        MongoSandboxStore::open(&seed.client, &seed.database)
            .await
            .unwrap(),
    );
    let standing = Arc::new(Standing {
        verdict: Mutex::new(CreditAdmission::Restricted),
        calls: Mutex::new(Vec::new()),
    });
    sandbox_store
        .install_credit_standing(standing.clone())
        .unwrap();
    seed.store.install_credit_store(sandbox_store).unwrap();

    assert_eq!(
        seed.store
            .admit_launch(LaunchAdmission {
                launch: original,
                trigger: public.clone(),
                events: vec![LaunchEventKind::Created],
            })
            .await
            .unwrap(),
        LaunchAdmissionResult::Existing(draft.clone())
    );
    assert!(standing.calls.lock().unwrap().is_empty());

    let denied = launch(&public, 'c', 'd');
    assert_eq!(
        seed.store
            .admit_launch(LaunchAdmission {
                launch: denied.clone(),
                trigger: public.clone(),
                events: vec![LaunchEventKind::Created],
            })
            .await,
        Err(LaunchStoreError::CreditRestricted)
    );
    assert!(seed
        .store
        .launch(&denied.id, &payer)
        .await
        .unwrap()
        .is_none());
    assert_eq!(stats(&seed, &public).await.launches_total, 1);

    let mut started = draft.clone();
    started
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: vec![],
            confirmed_at: LATER.into(),
        })
        .unwrap();
    let start = LaunchCommit {
        expected_revision: draft.revision,
        launch: started,
        event_at: LATER.into(),
        events: vec![
            LaunchEventKind::ConfirmationRecorded,
            LaunchEventKind::StateChanged {
                from: LaunchState::Draft,
                to: LaunchState::Resolving,
            },
        ],
    };
    assert_eq!(
        seed.store.commit_launch(start.clone()).await,
        Err(LaunchStoreError::CreditRestricted)
    );
    assert_eq!(
        seed.store.launch(&draft.id, &payer).await.unwrap(),
        Some(draft.clone())
    );
    assert_eq!(
        seed.store
            .launch_events(&draft.id, &payer, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(seed
        .store
        .due_launches(LATEST, 10)
        .await
        .unwrap()
        .is_empty());

    *standing.verdict.lock().unwrap() = CreditAdmission::Allowed;
    assert_eq!(
        seed.store.commit_launch(start).await.unwrap().state,
        LaunchState::Resolving
    );
    assert_eq!(
        seed.store.due_launches(LATEST, 10).await.unwrap(),
        [draft.id]
    );
    assert_eq!(
        *standing.calls.lock().unwrap(),
        [
            ("preflight", payer.clone()),
            ("session", payer.clone()),
            ("preflight", payer.clone()),
            ("session", payer.clone()),
            ("preflight", payer.clone()),
            ("session", payer),
        ]
    );
    seed.client.database(&seed.database).drop().await.unwrap();
}
