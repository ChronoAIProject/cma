use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::CreditAdmission;
use layer2_core::sandbox::agent_io::AgentCommandAuditStore;
use layer2_core::sandbox::store::PageRequest;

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
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Unavailable));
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
        standing.set(verdict);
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

    standing.set(CreditAdmission::Allowed);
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
    let calls = ["preflight", "session", "preflight", "session", "preflight", "session"]
        .map(|phase| (phase, payer.clone()));
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    let replay = store
        .schedule_command_revival(fixture.proof(MAX_MEMBERSHIP_AGE).await)
        .await
        .unwrap();
    assert!(
        matches!(replay, SandboxLifecycleCommandResult::Accepted(outcome)
        if outcome.disposition == SandboxLifecycleCommandDisposition::AlreadyScheduled)
    );
    assert_eq!(fixture.documents().await, committed);
    assert_eq!(standing.calls(), calls);
    client.database(&name).drop().await.unwrap();
}
