use std::sync::Arc;

use super::target_baseline::SandboxBaselines;
use crate::store::MongoSandboxStore;
use cma_connections::{
    test_support::resolve, ConnectionBaselineLookup, ConnectionError, ConnectionProvenanceLookup,
};
use layer2_core::sandbox::SandboxPolicy;
use layer2_core::{
    sandbox::store::{AgentProvenanceStore, SandboxStore},
    AgentId, Caller, Capability, ServiceId,
};
use layer2_core::{Authorization, SubjectId};

async fn services(
    store: &MongoSandboxStore,
    baseline: &dyn ConnectionBaselineLookup,
    caller: &Caller,
    id: &AgentId,
    requested: &[String],
) -> Result<Vec<ServiceId>, ConnectionError> {
    resolve(store, baseline, caller, id, requested)
        .await
        .map(|target| target.services)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants() {
    let (client, name, store, original) =
        crate::store::agent_access_requests::tests::approved_fixture().await;
    let baseline = vec![
        ServiceId::new("chrono-llm-public"),
        ServiceId::new("ornn-api"),
    ];
    let policy = SandboxBaselines(Arc::new(SandboxPolicy {
        baseline_services: baseline,
        ..Default::default()
    }));
    let caller = Caller {
        subject: original.requester.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let selected = ["api-github", "chrono-llm-public", "ornn-api"]
        .map(String::from)
        .to_vec();
    let before = store
        .get_sandbox(&original.requester.sandbox_id)
        .await
        .unwrap();
    let pending = store.read_access_request(&original.id).await.unwrap();
    let stored_agent = store
        .agent_provenance_snapshot(&original.requester.agent_id)
        .await
        .unwrap()
        .resource
        .lineage
        .agent
        .unwrap();
    let provenance = store
        .agent_provenance(&original.requester.agent_id)
        .await
        .unwrap();
    assert_eq!(provenance.person_owner.as_ref(), Some(&caller.subject));
    assert_eq!(provenance.agent.owner, stored_agent.owner);
    assert_eq!(provenance.agent.sandbox, stored_agent.sandbox_id);
    assert_eq!(provenance.agent.status, stored_agent.status);
    assert_eq!(
        provenance.agent_stopping,
        stored_agent.requested_stop_reason.is_some()
    );
    assert_eq!(
        provenance.agent_runtime_generation,
        stored_agent.conversation.runtime_generation
    );
    let stored_sandbox = before.as_ref().unwrap();
    let expected_runtime = stored_sandbox.runtime.as_ref();
    let expected_scope = stored_sandbox.credential.service_scope.as_ref();
    assert_eq!(provenance.sandbox.id, stored_sandbox.id);
    assert_eq!(provenance.sandbox.owner, stored_sandbox.owner);
    assert_eq!(provenance.sandbox.status, stored_sandbox.status);
    let grants = stored_sandbox.credential.effective_reaches();
    assert_eq!(
        provenance.sandbox.profile.services_for_grants(&grants),
        stored_sandbox
            .profile
            .content
            .connection_services_for_grants(&grants)
    );
    let binding = &provenance.sandbox.binding;
    assert_eq!(
        binding.runtime_generation,
        expected_runtime.and_then(|runtime| runtime.provision_generation)
    );
    assert_eq!(
        binding.scope_runtime_matches,
        expected_runtime
            .zip(expected_scope)
            .map(|(runtime, scope)| runtime == &scope.runtime)
    );
    assert_eq!(
        binding.generation_floor,
        stored_sandbox.credential.service_access_generation_floor()
    );
    let mut result = services(
        &store,
        &policy,
        &caller,
        &original.requester.agent_id,
        &selected,
    )
    .await
    .unwrap();
    result.sort();
    assert_eq!(
        result,
        selected
            .iter()
            .cloned()
            .map(ServiceId::new)
            .collect::<Vec<_>>()
    );
    for selected in [
        vec!["api-github".into()],
        vec![
            "chrono-llm-public".into(),
            "ornn-api".into(),
            "ornn-api".into(),
        ],
        vec!["bad/slug".into()],
    ] {
        assert_eq!(
            services(
                &store,
                &policy,
                &caller,
                &original.requester.agent_id,
                &selected
            )
            .await,
            Err(ConnectionError::Changed)
        );
    }
    let foreign = Caller {
        subject: SubjectId::new("foreign"),
        authorization: caller.authorization.clone(),
    };
    assert_eq!(
        services(
            &store,
            &policy,
            &foreign,
            &original.requester.agent_id,
            &selected
        )
        .await,
        Err(ConnectionError::NotFound)
    );
    let forbidden = Caller {
        subject: caller.subject.clone(),
        authorization: Authorization::new([Capability::CreateSandbox]),
    };
    assert_eq!(
        services(
            &store,
            &policy,
            &forbidden,
            &original.requester.agent_id,
            &selected
        )
        .await,
        Err(ConnectionError::Forbidden)
    );
    assert_eq!(
        store
            .get_sandbox(&original.requester.sandbox_id)
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        store.read_access_request(&original.id).await.unwrap(),
        pending
    );
    client.database(&name).drop().await.unwrap();
}
