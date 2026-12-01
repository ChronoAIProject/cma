use super::*;
use layer2_core::sandbox::SandboxWorkState;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_hot_scope_binds_connection_to_original_approval_and_generation() {
    use layer2_core::sandbox::ServiceConnectionSelection;
    let service = ServiceId::new("github");
    let connection = ServiceConnectionSelection {
        service: service.clone(),
        connection_id: "repository-connection".into(),
    };
    let replacement = ServiceConnectionSelection {
        connection_id: "other-connection".into(),
        ..connection.clone()
    };
    let (client, name, store, record) =
        super::super::super::tests::approved_fixture_with_connection(Some(connection.clone()))
            .await;
    let lease = record.lease.as_ref().unwrap();
    let authority = match record.decision.as_ref().unwrap() {
        AgentAccessDecision::Approved { authorization, .. } => authorization.clone(),
        _ => panic!("expected approved fixture"),
    };
    let granted = store
        .grant_live_access_request_services(lease)
        .await
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let after = sandbox(&reopened, &record).await;
    let scope = after.credential.service_scope.as_ref().unwrap();
    assert_eq!(scope.connection.as_ref(), Some(&connection));
    assert_eq!(
        Some(scope.credential_generation_floor),
        granted.progress.grant_generation_floor
    );
    assert_eq!(scope.authorized_by, record.requester.owner);
    assert_eq!(scope.services, vec![service.clone()]);
    assert_eq!(
        reopened
            .approve_agent_access_with_connection(
                &record.requester.owner,
                &record.requester.agent_id,
                &record.id,
                vec![service.clone()],
                Some(connection.clone()),
                &[],
                authority.clone(),
                "approve-fixture",
            )
            .await,
        Ok(granted.clone())
    );
    assert_eq!(
        reopened
            .approve_agent_access_with_connection(
                &record.requester.owner,
                &record.requester.agent_id,
                &record.id,
                vec![service.clone()],
                Some(replacement.clone()),
                &[],
                authority.clone(),
                "approve-fixture",
            )
            .await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(
        reopened.grant_live_access_request_services(lease).await,
        Ok(granted)
    );
    assert_eq!(sandbox(&reopened, &record).await, after);

    // Model settled credential delivery in the fixture. Exact provider mint and
    // runtime delivery are unavailable in this reader-only slice.
    let settled = reopened
        .fail_access_request(lease, "fixture_delivery_finished")
        .await
        .unwrap();
    let first_revision = scope.revision;
    let mut after = after;
    after.credential.key_generation += 1;
    let current = after.credential.current.as_mut().unwrap();
    current.generation = after.credential.key_generation;
    current.provider_key_id = "fixture-repository-key".into();
    after.work = SandboxWorkState::settled(after.updated_at.clone());
    put(&reopened, &after).await;

    let mut proposal = record.proposal.clone();
    proposal.request_key = "switch-connection-proposal".into();
    let change = reopened
        .request_agent_access(record.requester.clone(), proposal)
        .await
        .unwrap();
    let binding = ConnectionApprovalBinding {
        sandbox_id: after.id.clone(),
        scope_revision: first_revision,
        credential_generation: after.credential.key_generation,
    };
    let stale_binding = ConnectionApprovalBinding {
        credential_generation: binding.credential_generation - 1,
        ..binding.clone()
    };
    assert_eq!(
        reopened
            .approve_agent_access_bound(
                &change.requester.owner,
                &change.requester.agent_id,
                &change.id,
                vec![service.clone()],
                Some(replacement.clone()),
                Some(stale_binding.clone()),
                &[],
                authority.clone(),
                "switch-connection-approval",
            )
            .await,
        Err(AgentAccessError::StaleGithubApproval)
    );
    // A definite stale consent refusal leaves the exact pending request intact.
    assert_eq!(
        reopened
            .github_approval_replay(
                &change.requester.owner,
                &change.requester.agent_id,
                &change.id,
                std::slice::from_ref(&service),
                &replacement,
                &stale_binding,
                "switch-connection-approval",
            )
            .await,
        Ok(None)
    );
    assert_eq!(sandbox(&reopened, &record).await, after);
    let approved = reopened
        .approve_agent_access_bound(
            &change.requester.owner,
            &change.requester.agent_id,
            &change.id,
            vec![service.clone()],
            Some(replacement.clone()),
            Some(binding.clone()),
            &[],
            authority.clone(),
            "switch-connection-approval",
        )
        .await
        .unwrap();
    assert_eq!(approved.expected_scope_revision, Some(first_revision));
    assert_eq!(approved.approved_connection_binding(), Some(&binding));
    assert_eq!(
        reopened
            .approve_agent_access_bound(
                &change.requester.owner,
                &change.requester.agent_id,
                &change.id,
                vec![service.clone()],
                Some(replacement.clone()),
                Some(stale_binding),
                &[],
                authority.clone(),
                "switch-connection-approval",
            )
            .await,
        Err(AgentAccessError::Conflict)
    );
    let claimed = reopened
        .claim_access_request("switch-connection-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, change.id);
    let next_lease = claimed.lease.as_ref().unwrap();
    let switching = reopened
        .grant_live_access_request_services(next_lease)
        .await
        .unwrap();
    let switched = sandbox(&reopened, &record).await;
    let scope = switched.credential.service_scope.as_ref().unwrap();
    assert_eq!(scope.connection.as_ref(), Some(&replacement));
    assert_eq!(scope.revision, first_revision + 1);
    assert_eq!(
        scope.credential_generation_floor,
        after.credential.key_generation + 1
    );
    assert_eq!(switched.runtime, after.runtime);
    assert_eq!(
        reopened
            .grant_live_access_request_services(next_lease)
            .await,
        Ok(switching)
    );
    assert_eq!(
        reopened
            .approve_agent_access_with_connection(
                &record.requester.owner,
                &record.requester.agent_id,
                &record.id,
                vec![service],
                Some(connection),
                &[],
                authority,
                "approve-fixture",
            )
            .await,
        Ok(settled)
    );
    assert_eq!(sandbox(&reopened, &record).await, switched);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_github_selection_readback_changes_only_after_reauthorization_delivery() {
    use layer2_core::sandbox::ServiceConnectionSelection;

    let service = ServiceId::new(crate::trigger::GITHUB_SERVICE);
    let profile_only = ServiceConnectionSelection {
        service: service.clone(),
        connection_id: "profile-only".into(),
    };
    let repository_access = ServiceConnectionSelection {
        service: service.clone(),
        connection_id: "repository-access".into(),
    };
    let (client, name, store, initial) =
        super::super::super::tests::approved_fixture_with_connection(Some(profile_only.clone()))
            .await;
    let requester = &initial.requester;
    let initial_lease = initial.lease.as_ref().unwrap();
    store
        .grant_live_access_request_services(initial_lease)
        .await
        .unwrap();
    store
        .fail_access_request(initial_lease, "fixture_ends_initial_request")
        .await
        .unwrap();
    let mut sandbox_state = sandbox(&store, &initial).await;
    model_delivered_credential(&mut sandbox_state);
    put(&store, &sandbox_state).await;

    let before = store
        .github_approval_context(&requester.owner, &requester.agent_id)
        .await
        .unwrap();
    assert_eq!(
        before.current_user_service_id.as_deref(),
        Some(profile_only.connection_id.as_str())
    );

    let mut proposal = initial.proposal.clone();
    proposal.request_key = "repository-reauthorization".into();
    let pending = store
        .request_agent_access(requester.clone(), proposal)
        .await
        .unwrap();
    let binding = ConnectionApprovalBinding {
        sandbox_id: before.sandbox_id.clone(),
        scope_revision: before.scope_revision,
        credential_generation: before.credential_generation,
    };
    let authority = match initial.decision.as_ref().unwrap() {
        AgentAccessDecision::Approved { authorization, .. } => authorization.clone(),
        _ => panic!("expected approved fixture"),
    };
    let approved = store
        .approve_agent_access_bound(
            &requester.owner,
            &requester.agent_id,
            &pending.id,
            vec![service],
            Some(repository_access.clone()),
            Some(binding),
            &[],
            authority,
            "approve-repository-connection",
        )
        .await
        .unwrap();
    assert_eq!(approved.approved_connection(), Some(&repository_access));
    assert_eq!(
        store
            .github_approval_context(&requester.owner, &requester.agent_id)
            .await
            .unwrap(),
        before
    );

    let claimed = store
        .claim_access_request("repository-reauthorization-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, pending.id);
    let updating = store
        .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
        .await
        .unwrap();
    let floor = updating.progress.grant_generation_floor.unwrap();
    let rotating = store
        .github_approval_context(&requester.owner, &requester.agent_id)
        .await
        .unwrap();
    assert_eq!(rotating.current_user_service_id, None);
    assert_eq!(rotating.scope_revision, before.scope_revision + 1);
    assert_eq!(rotating.credential_generation, floor);

    let mut renewed = sandbox(&store, &initial).await;
    model_delivered_credential(&mut renewed);
    put(&store, &renewed).await;
    let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
    let after = reader
        .github_approval_context(&requester.owner, &requester.agent_id)
        .await
        .unwrap();
    assert_eq!(
        after.current_user_service_id.as_deref(),
        Some(repository_access.connection_id.as_str())
    );
    assert_eq!(after.sandbox_id, before.sandbox_id);
    assert_eq!(after.scope_revision, rotating.scope_revision);
    assert_eq!(after.credential_generation, floor + 1);
    println!(
        "github_selection_readback before={profile}:{before_revision}:{before_generation} rotating=none:{rotating_revision}:{rotating_generation} after={repo}:{after_revision}:{after_generation}",
        profile = profile_only.connection_id,
        repo = repository_access.connection_id,
        before_revision = before.scope_revision,
        before_generation = before.credential_generation,
        rotating_revision = rotating.scope_revision,
        rotating_generation = rotating.credential_generation,
        after_revision = after.scope_revision,
        after_generation = after.credential_generation,
    );
    client.database(&name).drop().await.unwrap();
}

// The read-back consumes persisted delivery state. The fixture models the
// credential worker's acknowledgement at that boundary.
fn model_delivered_credential(sandbox: &mut Sandbox) {
    let generation = sandbox.credential.next_generation().unwrap();
    let current = sandbox.credential.current.as_mut().unwrap();
    current.generation = generation;
    current.provider_key_id = format!("fixture-generation-{generation}");
    sandbox.credential.key_generation = generation;
    sandbox.credential.delivered = true;
    sandbox.work = SandboxWorkState::settled(sandbox.updated_at.clone());
}
