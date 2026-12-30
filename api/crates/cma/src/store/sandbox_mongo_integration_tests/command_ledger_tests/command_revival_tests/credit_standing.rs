use super::*;
use cma_core_store::credit_standing::{
    CreditAdmission, CreditObservation, CreditPreflight, CreditRead, CreditStart, CreditStopTarget,
    OwnerCreditStanding,
};
use layer2_core::sandbox::agent_io::AgentCommandAuditStore;
use layer2_core::sandbox::store::PageRequest;
use mongodb::{error::Result, ClientSession};
use std::sync::Mutex;

struct Standing {
    verdict: Mutex<CreditAdmission>,
    calls: Mutex<Vec<(&'static str, SubjectId)>>,
}

#[async_trait::async_trait]
impl OwnerCreditStanding for Standing {
    async fn preflight(&self, payer: &SubjectId, start: CreditStart) -> Result<CreditPreflight> {
        assert_eq!(start, CreditStart::FreshRuntime);
        self.calls
            .lock()
            .unwrap()
            .push(("preflight", payer.clone()));
        let read = match *self.verdict.lock().unwrap() {
            CreditAdmission::Unavailable => CreditRead::Unknown,
            CreditAdmission::Allowed | CreditAdmission::Restricted => {
                let observed_at_ms =
                    u64::try_from(mongodb::bson::DateTime::now().timestamp_millis()).unwrap();
                CreditRead::Refreshed(CreditObservation {
                    revision: 7,
                    observed_at_ms,
                    valid_until_ms: observed_at_ms + 10_000,
                })
            }
        };
        Ok(CreditPreflight {
            payer: payer.clone(),
            start,
            read,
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
        assert_eq!(preflight.start, CreditStart::FreshRuntime);
        self.calls.lock().unwrap().push(("session", payer.clone()));
        Ok(*self.verdict.lock().unwrap())
    }

    async fn refresh_restriction(&self, _: &SubjectId) -> Result<Option<CreditObservation>> {
        panic!("Command Revive must not request stop authority")
    }

    async fn fence_credit_stop_in_session(
        &self,
        _: &mut ClientSession,
        _: &SubjectId,
        _: CreditObservation,
        _: &CreditStopTarget,
        _: u64,
    ) -> Result<bool> {
        panic!("Command Revive must not write standing")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn bound_message_revive_requires_fresh_payer_standing_and_replay_skips_it() {
    let (client, name) = database("command_revival_credit").await;
    let mut fixture = Fixture::new(&client, &name).await;
    let revision = fixture.agent.revision;
    fixture.agent.status = AgentStatus::Paused;
    fixture.agent.revision += 1;
    let store = &fixture.store;
    store
        .save_agent(revision, fixture.agent.clone())
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let payer = fixture.parent.owner.clone();
    assert_ne!(payer, context().caller.subject);
    let standing = Arc::new(Standing {
        verdict: Mutex::new(CreditAdmission::Unavailable),
        calls: Mutex::new(Vec::new()),
    });
    store.install_credit_standing(standing.clone()).unwrap();

    let command_id = &fixture.command.receipt.envelope.command_id;
    let page = PageRequest::new(20, None).unwrap();
    let audits = store
        .command_authorization_audits(command_id, &page)
        .await
        .unwrap()
        .items;
    let before = fixture.documents().await;
    for (verdict, expected) in [
        (
            CreditAdmission::Unavailable,
            SandboxStoreError::Unavailable("owner credit standing is unavailable".into()),
        ),
        (
            CreditAdmission::Restricted,
            SandboxStoreError::CreditRestricted,
        ),
    ] {
        *standing.verdict.lock().unwrap() = verdict;
        let refused = store
            .schedule_command_revival(fixture.proof(MAX_MEMBERSHIP_AGE).await)
            .await;
        assert!(matches!(refused, Err(error) if error == expected));
        assert_eq!(fixture.documents().await, before);
        assert_eq!(
            store
                .command_authorization_audits(command_id, &page)
                .await
                .unwrap()
                .items,
            audits
        );
    }

    *standing.verdict.lock().unwrap() = CreditAdmission::Allowed;
    let admitted = store
        .schedule_command_revival(fixture.proof(MAX_MEMBERSHIP_AGE).await)
        .await
        .unwrap();
    assert!(
        matches!(admitted, SandboxLifecycleCommandResult::Accepted(outcome)
        if outcome.disposition == SandboxLifecycleCommandDisposition::Scheduled
            && outcome.sandbox.status == SandboxStatus::Reviving)
    );
    let committed = fixture.documents().await;
    let calls = vec![("preflight", payer.clone()), ("session", payer)].repeat(3);
    assert_eq!(*standing.calls.lock().unwrap(), calls);

    *standing.verdict.lock().unwrap() = CreditAdmission::Restricted;
    let replay = store
        .schedule_command_revival(fixture.proof(MAX_MEMBERSHIP_AGE).await)
        .await
        .unwrap();
    assert!(
        matches!(replay, SandboxLifecycleCommandResult::Accepted(outcome)
        if outcome.disposition == SandboxLifecycleCommandDisposition::AlreadyScheduled)
    );
    assert_eq!(fixture.documents().await, committed);
    assert_eq!(*standing.calls.lock().unwrap(), calls);
    client.database(&name).drop().await.unwrap();
}
