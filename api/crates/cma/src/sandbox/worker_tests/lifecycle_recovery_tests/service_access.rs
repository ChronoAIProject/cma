use super::*;
use layer2_core::sandbox::store::{SandboxTransaction, SandboxTransactionStore};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn service_access_revives_with_new_authority_and_preserves_existing_conversation() {
    let mut fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image())
        .await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let paused = fixture.pause(&active).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert!(paused.credential.source.is_managed());
    assert_eq!(fixture.managed_provider().mint_requests().len(), 1);
    let pause_at = layer2_core::now_rfc3339();
    let mut granted = paused.clone();
    let grant = granted
        .grant_service_access(
            &active.owner,
            &[ServiceId::new("api-github")],
            pause_at.clone(),
        )
        .unwrap()
        .unwrap();
    fixture
        .store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: paused.revision,
            sandbox: Box::new(granted.clone()),
            event_at: pause_at,
            event: SandboxEventKind::ServiceAccessGranted { grant },
        })
        .await
        .unwrap();
    assert_eq!(fixture.stored(&active.id).await, granted);
    admit_retained_revive(&fixture, &granted).await;
    let revived = fixture
        .drive(&active.id, SandboxStatus::Active, &image())
        .await;
    assert_eq!(revived.lifecycle.home, active.lifecycle.home);
    assert_eq!(revived.status, SandboxStatus::Active);
    assert_eq!(revived.profile, active.profile);
    assert_eq!(revived.credential.reaches, active.credential.reaches);
    assert_eq!(
        revived.credential.key_generation,
        granted.credential.key_generation + 1
    );
    assert!(!revived.needs_service_access_credential());
    let mint_requests = fixture.managed_provider().mint_requests();
    let [initial, fresh] = mint_requests.as_slice() else {
        panic!("expected one initial issuance and one retained Revive issuance");
    };
    let mut expected_services = initial["allowed_service_ids"].as_array().unwrap().clone();
    expected_services.push(serde_json::json!("provider-github-id"));
    expected_services.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
    let mut actual_services = fresh["allowed_service_ids"].as_array().unwrap().clone();
    actual_services.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
    assert_eq!(actual_services, expected_services);
    let current = revived.credential.current.as_ref().unwrap();
    assert!(current.generation > granted.credential.key_generation);
    assert_ne!(
        current.provider_key_id,
        paused.credential.current.as_ref().unwrap().provider_key_id
    );
    assert!(revived
        .credential
        .revoke_debt
        .iter()
        .any(|debt| debt.provider_key_id
            == paused.credential.current.as_ref().unwrap().provider_key_id));
    let restored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(restored.status, AgentStatus::Ready);
    assert_eq!(restored.worktree_id, agent.worktree_id);
    assert_eq!(
        restored.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert!(restored.conversation.first_message.is_none());
    let events = fixture
        .store
        .sandbox_events(&active.id, 0, 200)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::ServiceAccessGranted { .. }))
            .count(),
        1
    );
    assert_eq!(events.iter().filter(|event| matches!(event.kind, SandboxEventKind::CredentialChanged { key_generation } if key_generation == current.generation)).count(), 1);
    fixture.finish().await;
}
