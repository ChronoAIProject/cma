use super::*;
use crate::resource_access::*;
use crate::sandbox::store::{AgentProvenanceInventoryStore, PageRequest};
use crate::sandbox::{
    AgentCreationCategory, AgentProvenanceInventoryQuery, AgentProvenanceInventoryService,
};
use crate::{Authorization, Caller, Capability};

struct NoOrganization;
#[async_trait::async_trait]
impl OrganizationAuthority for NoOrganization {
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Err(MembershipError::Unavailable)
    }
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        Err(MembershipError::Unavailable)
    }
}

fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn service(store: Arc<InMemorySandboxStore>) -> Arc<AgentProvenanceInventoryService> {
    let access = Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(NoOrganization),
    ));
    AgentProvenanceInventoryService::new(store, access)
}

async fn create(store: &InMemorySandboxStore, index: usize, origin: AgentOrigin) -> AgentId {
    let mut request = admission("unused");
    request.agent_id = AgentId(format!("agt_inventory_{index:03}"));
    request.creation_key = format!("manual:{}", request.agent_id);
    request.origin = origin;
    let id = request.agent_id.clone();
    store.admit_agent(request).await.unwrap();
    id
}

#[tokio::test]
async fn provenance_inventory_filters_legacy_evidence_and_pages_past_excluded_candidates() {
    let store = Arc::new(ready_store(3).await);
    for index in 0..202 {
        let id = create(&store, index, AgentOrigin::Manual).await;
        store.lock().domain.agents.get_mut(&id).unwrap().status = AgentStatus::Deleted;
    }
    let unknown = AgentId("agt_inventory_201".into());
    {
        let mut state = store.lock();
        state.domain.agent_creation_provenance.clear();
        state.domain.agent_logs.remove(&unknown);
    }
    let before = store.lock().clone();
    let service = service(store.clone());
    let query = AgentProvenanceInventoryQuery {
        creation_origin: Some(AgentCreationCategory::LegacyUnknown),
        ..Default::default()
    };
    let first = service
        .list_personal(&owner(), &query, &PageRequest::new(2, None).unwrap())
        .await
        .unwrap();
    assert!(first.items.is_empty());
    assert_eq!(first.next.as_deref(), Some("agt_inventory_199"));
    let second = service
        .list_personal(&owner(), &query, &PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].agent_id, unknown);
    assert!(second.next.is_none());
    let manual = AgentProvenanceInventoryQuery {
        creation_origin: Some(AgentCreationCategory::Manual),
        ..Default::default()
    };
    let first = service
        .list_personal(&owner(), &manual, &PageRequest::new(2, None).unwrap())
        .await
        .unwrap();
    assert_eq!(first.next.as_deref(), Some("agt_inventory_001"));
    assert_eq!(first.items.len(), 2);
    let second = service
        .list_personal(&owner(), &manual, &PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap();
    assert_eq!(second.items[0].agent_id.as_str(), "agt_inventory_002");
    let after = store.lock();
    assert_eq!(before.domain.agents, after.domain.agents);
    assert_eq!(before.domain.agent_logs, after.domain.agent_logs);
    assert_eq!(
        before.domain.agent_creation_provenance,
        after.domain.agent_creation_provenance
    );
    assert_eq!(before.resource_policies, after.resource_policies);
}

#[tokio::test]
async fn provenance_inventory_rejects_another_agents_valid_creation_record() {
    let store = ready_store(3).await;
    let first = create(&store, 0, AgentOrigin::Manual).await;
    create(&store, 1, AgentOrigin::Manual).await;
    let mut scan = store
        .scan_personal_agent_provenance_inventory(
            &owner().subject,
            &Default::default(),
            &PageRequest::new(2, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(scan.complete.len(), 2);
    let other = scan.complete.pop().unwrap();
    let row = &mut scan.complete[0];
    row.validate(&first).unwrap();
    row.state.creation = other.state.creation;
    row.state.validate().unwrap();
    assert!(matches!(
        row.validate(&first),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[tokio::test]
async fn provenance_inventory_keeps_retained_deleted_agents_and_refuses_corrupt_lookahead() {
    let store = Arc::new(ready_store(3).await);
    let first = create(&store, 0, AgentOrigin::Manual).await;
    let second = create(&store, 1, AgentOrigin::Manual).await;
    store.lock().domain.agents.get_mut(&first).unwrap().status = AgentStatus::Deleted;
    let service = service(store.clone());
    let query = AgentProvenanceInventoryQuery::default();
    let page = service
        .list_personal(&owner(), &query, &PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert_eq!(page.items[0].status, AgentStatus::Deleted);
    assert_eq!(page.next.as_deref(), Some(first.as_str()));
    store
        .lock()
        .domain
        .agent_creation_provenance
        .get_mut(&second)
        .unwrap()
        .agent_created_at = "corrupt".into();
    assert!(matches!(
        service
            .list_personal(&owner(), &query, &PageRequest::new(1, None).unwrap())
            .await,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Corrupt
        ))
    ));
}

#[tokio::test]
async fn provenance_inventory_personal_scope_excludes_explicit_org_even_with_same_subject() {
    let store = Arc::new(ready_store(3).await);
    create(&store, 0, AgentOrigin::Manual).await;
    let root = store.lock().domain.sandboxes.values().next().unwrap().clone();
    store.lock().resource_policies.insert(
        root.id.clone(),
        ResourcePolicyRecord {
            sandbox_id: root.id,
            sandbox_created_at: root.created_at,
            owner: ResourceOwner::Organization {
                subject: root.owner.clone(),
            },
            organization_evidence: Some(OrganizationOwnershipEvidence {
                issuer: "https://identity.test".into(),
                organization: root.owner,
                admitted_by: ResourceActor::Human {
                    subject: SubjectId::new("admin"),
                },
                verified_at: NOW.into(),
            }),
            revision: 1,
        },
    );
    assert!(store
        .scan_agent_provenance_inventory(
            &ResourceOwner::Person {
                subject: owner().subject
            },
            &Default::default(),
            &PageRequest::default()
        )
        .await
        .unwrap()
        .is_empty());
    assert!(service(store)
        .list_personal(
            &owner(),
            &AgentProvenanceInventoryQuery::default(),
            &PageRequest::default()
        )
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn provenance_inventory_prefers_current_agent_title_over_stale_metadata_description() {
    use crate::sandbox::AgentDescriptionSource::{PromptPreview, ProviderTitle};
    let store = Arc::new(ready_store(8).await);
    let stale_provider = create(&store, 0, AgentOrigin::Manual).await;
    let stale_legacy = create(&store, 1, AgentOrigin::Manual).await;
    let stale_preview = create(&store, 2, AgentOrigin::Manual).await;
    let owner_renamed = create(&store, 3, AgentOrigin::Manual).await;
    {
        let mut state = store.lock();
        for (id, description, source) in [
            (&stale_provider, "New Agent", Some(ProviderTitle)),
            (&stale_legacy, "New Agent", None),
            (
                &stale_preview,
                "Check git status without modifying files",
                Some(PromptPreview),
            ),
        ] {
            let agent = state.domain.agents.get_mut(id).unwrap();
            agent.title = Some("Read Only Git Repository Checks".into());
            let metadata = &mut agent.conversation.observations.metadata;
            metadata.description = Some(description.into());
            metadata.description_source = source;
            metadata.description_is_setup_preview = false;
        }
        let renamed = state.domain.agents.get_mut(&owner_renamed).unwrap();
        renamed.conversation.preferences.title = Some("Owner chosen title".into());
        renamed.title = Some("Read Only Git Repository Checks".into());
        renamed.conversation.observations.metadata.description = Some("New Agent".into());
        renamed
            .conversation
            .observations
            .metadata
            .description_source = Some(ProviderTitle);
    }
    let page = service(store)
        .list_personal(
            &owner(),
            &AgentProvenanceInventoryQuery::default(),
            &PageRequest::default(),
        )
        .await
        .unwrap();
    let titles: std::collections::HashMap<_, _> = page
        .items
        .into_iter()
        .map(|row| (row.agent_id, row.title))
        .collect();
    assert_eq!(
        titles[&stale_provider].as_deref(),
        Some("Read Only Git Repository Checks")
    );
    assert_eq!(
        titles[&stale_legacy].as_deref(),
        Some("Read Only Git Repository Checks")
    );
    assert_eq!(
        titles[&stale_preview].as_deref(),
        Some("Read Only Git Repository Checks")
    );
    assert_eq!(
        titles[&owner_renamed].as_deref(),
        Some("Owner chosen title")
    );
}

#[tokio::test]
async fn provenance_inventory_title_fallbacks_skip_default_placeholders_and_setup_previews() {
    use crate::sandbox::AgentDescriptionSource::{PromptPreview, ProviderTitle};
    let store = Arc::new(ready_store(8).await);
    let untitled_with_metadata = create(&store, 0, AgentOrigin::Manual).await;
    let id_placeholder = create(&store, 1, AgentOrigin::Manual).await;
    let prefixed_placeholder = create(&store, 2, AgentOrigin::Manual).await;
    let setup_only = create(&store, 3, AgentOrigin::Manual).await;
    let provider_setup_text = create(&store, 4, AgentOrigin::Manual).await;
    let placeholder_without_metadata = create(&store, 5, AgentOrigin::Manual).await;
    let blank_title = create(&store, 6, AgentOrigin::Manual).await;
    let padded_title = create(&store, 7, AgentOrigin::Manual).await;
    {
        let mut state = store.lock();
        let untitled = state.domain.agents.get_mut(&untitled_with_metadata).unwrap();
        untitled.title = None;
        untitled.conversation.observations.metadata.description =
            Some("  Provider task summary  ".into());
        untitled
            .conversation
            .observations
            .metadata
            .description_source = Some(ProviderTitle);

        let raw_id = state.domain.agents.get_mut(&id_placeholder).unwrap();
        raw_id.title = Some(id_placeholder.to_string());
        raw_id.conversation.observations.metadata.description =
            Some("Initial prompt preview".into());
        raw_id.conversation.observations.metadata.description_source = Some(PromptPreview);

        let prefixed = state.domain.agents.get_mut(&prefixed_placeholder).unwrap();
        prefixed.title = Some(format!("Agent {prefixed_placeholder}"));
        prefixed.conversation.observations.metadata.description =
            Some("Native session title".into());
        prefixed
            .conversation
            .observations
            .metadata
            .description_source = Some(ProviderTitle);

        let setup = state.domain.agents.get_mut(&setup_only).unwrap();
        setup.title = None;
        setup.conversation.observations.metadata.description =
            Some("Prepare this empty workspace and wait for the owner.".into());
        setup.conversation.observations.metadata.description_source = Some(PromptPreview);
        setup
            .conversation
            .observations
            .metadata
            .description_is_setup_preview = true;

        let explicit_setup = state.domain.agents.get_mut(&provider_setup_text).unwrap();
        explicit_setup.title = None;
        explicit_setup
            .conversation
            .observations
            .metadata
            .description = Some("Prepare this empty workspace and wait for the owner.".into());
        explicit_setup
            .conversation
            .observations
            .metadata
            .description_source = Some(ProviderTitle);
        explicit_setup
            .conversation
            .observations
            .metadata
            .description_is_setup_preview = true;

        let bare_placeholder = state.domain.agents.get_mut(&placeholder_without_metadata).unwrap();
        bare_placeholder.title = Some(format!("Agent {placeholder_without_metadata}"));

        let blank = state.domain.agents.get_mut(&blank_title).unwrap();
        blank.title = Some("   ".into());
        blank.conversation.observations.metadata.description =
            Some("  Fallback description  ".into());

        let padded = state.domain.agents.get_mut(&padded_title).unwrap();
        padded.title = Some("  Generated title  ".into());
        padded.conversation.observations.metadata.description = Some("New Agent".into());
    }
    let page = service(store)
        .list_personal(
            &owner(),
            &AgentProvenanceInventoryQuery::default(),
            &PageRequest::default(),
        )
        .await
        .unwrap();
    let titles: std::collections::HashMap<_, _> = page
        .items
        .into_iter()
        .map(|row| (row.agent_id, row.title))
        .collect();
    assert_eq!(
        titles[&untitled_with_metadata].as_deref(),
        Some("Provider task summary")
    );
    assert_eq!(
        titles[&id_placeholder].as_deref(),
        Some("Initial prompt preview")
    );
    assert_eq!(
        titles[&prefixed_placeholder].as_deref(),
        Some("Native session title")
    );
    assert_eq!(titles[&setup_only], None);
    assert_eq!(
        titles[&provider_setup_text].as_deref(),
        Some("Prepare this empty workspace and wait for the owner.")
    );
    assert_eq!(
        titles[&placeholder_without_metadata].as_deref(),
        Some(format!("Agent {placeholder_without_metadata}").as_str())
    );
    assert_eq!(
        titles[&blank_title].as_deref(),
        Some("Fallback description")
    );
    assert_eq!(titles[&padded_title].as_deref(), Some("Generated title"));
}
