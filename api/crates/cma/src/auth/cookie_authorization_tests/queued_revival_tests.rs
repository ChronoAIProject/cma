use super::*;
use layer2_core::sandbox::SandboxStatus;

async fn paused(owner: &str) -> (ResourceFixture, AdmittedAgentCommand) {
    let fixture = ResourceFixture::with_owner(owner).await;
    let command = fixture.reserve().await;
    let mut agent = fixture
        .store
        .get_agent(&fixture.envelope.agent_id)
        .await
        .unwrap()
        .unwrap();
    let mut parent = fixture
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    parent.status = SandboxStatus::Paused;
    parent.revision += 1;
    fixture
        .store
        .save_sandbox(parent.revision - 1, parent)
        .await
        .unwrap();
    agent.status = AgentStatus::Paused;
    agent.conversation.conversation_id = Some("paused-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = 1;
    agent.revision += 1;
    agent.validate_conversation().unwrap();
    fixture
        .store
        .save_agent(agent.revision - 1, agent)
        .await
        .unwrap();
    (fixture, command)
}

#[tokio::test]
async fn paused_followup_verifies_identity_once_per_attempt_and_checks_both_permissions() {
    for owner in ["owner", "resource-owner", "org"] {
        let (fixture, command) = paused(owner).await;
        let control = &fixture.identity.control;
        for _ in 0..2 {
            let before = control.introspection_requests.load(Ordering::SeqCst);
            let memberships = control.organization_requests.load(Ordering::SeqCst);
            let proof = fixture
                .identity
                .auth
                .authorize_queued_command(&fixture.access, &command)
                .await
                .unwrap();
            let QueuedCommandAuthorization::Revive(proof) = proof else {
                panic!("paused follow-up must carry a revival grant");
            };
            proof.require_command(&command).unwrap();
            let mut changed = command.clone();
            changed.revision += 1;
            assert!(proof.require_command(&changed).is_err());
            assert_eq!(proof.authorization_audits().unwrap().len(), 2);
            assert_eq!(
                control.introspection_requests.load(Ordering::SeqCst) - before,
                1
            );
            assert_eq!(
                control.organization_requests.load(Ordering::SeqCst) - memberships,
                if owner == "owner" { 0 } else { 2 }
            );
        }
    }
}

#[tokio::test]
async fn independent_checks_do_not_supply_a_later_queued_attempt() {
    for owner in ["owner", "resource-owner", "org"] {
        let (fixture, command) = paused(owner).await;
        let control = &fixture.identity.control;
        let reads = || control.introspection_requests.load(Ordering::SeqCst);
        let before = reads();
        fixture.authorize().await.unwrap();
        let checked = reads();
        assert!(checked > before);
        fixture
            .identity
            .auth
            .authorize_command_revival(&fixture.access, &command)
            .await
            .unwrap();
        let prepared = reads();
        assert!(prepared > checked);
        fixture
            .identity
            .auth
            .authorize_queued_command(&fixture.access, &command)
            .await
            .unwrap();
        assert_eq!(reads() - prepared, 1);
    }
}

#[tokio::test]
async fn paused_attempt_never_extends_the_checked_grant() {
    let (fixture, command) = paused("owner").await;
    let proof = fixture
        .identity
        .auth
        .authorize_queued_command(&fixture.access, &command)
        .await
        .unwrap();
    let QueuedCommandAuthorization::Revive(proof) = proof else {
        panic!("paused follow-up must carry a revival grant");
    };
    tokio::time::pause();
    tokio::time::advance(MAX_MEMBERSHIP_AGE).await;
    assert!(proof.require_command(&command).is_err());
}

#[tokio::test]
async fn losing_identity_or_management_access_during_paused_check_refuses_revival() {
    for replace in [false, true] {
        let (fixture, command) = paused("resource-owner").await;
        let gate = Arc::new(Gate::default());
        fixture.identity.control.organization.write().await.gate = Some(gate.clone());
        let auth = fixture.identity.auth.clone();
        let access = fixture.access.clone();
        let queued = command.clone();
        let pending =
            tokio::spawn(async move { auth.authorize_queued_command(&access, &queued).await });
        tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
            .await
            .unwrap();
        if replace {
            gate.release.notify_one();
            tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
                .await
                .unwrap();
            fixture.identity.seed().await;
        } else {
            *fixture.identity.control.organization.write().await =
                Reply::json(json!({"id":"org", "your_role":"viewer"}));
        }
        gate.release.notify_one();
        let result = pending.await.unwrap();
        if replace {
            assert!(matches!(
                result,
                Err(ResourceCommandAuthorizationError::Custody(
                    CommandAuthorizationError::Unavailable
                ))
            ));
        } else {
            assert!(matches!(
                result,
                Err(ResourceCommandAuthorizationError::Resource(
                    ResourceAccessError::Access(_)
                ))
            ));
        }
        assert_eq!(
            fixture
                .store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(command)
        );
    }
}
