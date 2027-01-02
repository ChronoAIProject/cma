use super::*;
use crate::personal_services_fixture::Reader;
use layer1_public::rest::AgentLifecycleCreateRequest;
use layer2_core::{
    profiles::{
        ModelAccess, ProfileCapacityBounds, ProfilePage, ProfilePageRequest, ProfileStoreError,
        ProfileVisibility, PublicValueScanner, SandboxProfile, SandboxProfileContent,
        SandboxProfileRevision, SandboxProfileStore,
    },
    sandbox::{
        command_test_support::{insert_hierarchy, sandbox, NOW},
        store::{
            AgentStore, InMemorySandboxStore, Page, PageRequest, SandboxStore, SandboxStoreError,
            WorkspaceStore,
        },
        Agent, AgentStatus, Sandbox, Workspace,
    },
    AgentId, SandboxId, SandboxProfileId, WorkspaceId,
};

struct Profiles(Arc<Mutex<Calls>>);

fn content(name: &str) -> SandboxProfileContent {
    let mut content = sandbox("s", "owner").profile.content;
    content.model_access = ModelAccess::OwnCredentials;
    content.service_scopes = vec![ServiceId::new(name)];
    content
}

#[async_trait::async_trait]
impl SandboxProfileStore for Profiles {
    async fn sandbox_profile(
        &self,
        id: &SandboxProfileId,
    ) -> Result<Option<SandboxProfile>, ProfileStoreError> {
        self.0.lock().unwrap().review_order.push("profile");
        if id.0 == "unavailable" {
            return Err(ProfileStoreError::Unavailable("fixture".into()));
        }
        Ok(Some(SandboxProfile {
            id: id.clone(),
            owner: SubjectId::new("owner"),
            internal: false,
            availability: Default::default(),
            name: "Fixture".into(),
            description: String::new(),
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: content("draft"),
            draft_version: 2,
            created_at: NOW.into(),
            updated_at: NOW.into(),
            retired_at: None,
        }))
    }

    async fn sandbox_profile_revision(
        &self,
        id: &SandboxProfileId,
        revision: u32,
    ) -> Result<Option<SandboxProfileRevision>, ProfileStoreError> {
        self.0.lock().unwrap().review_order.push("revision");
        assert_eq!(id.0, "published");
        if revision == 2 {
            return Err(ProfileStoreError::Unavailable("fixture".into()));
        }
        Ok(Some(SandboxProfileRevision {
            profile_id: id.clone(),
            revision: 1,
            content: content("repo"),
            digest: "a".repeat(64),
            published_at: NOW.into(),
        }))
    }

    async fn create_sandbox_profile(&self, _: SandboxProfile) -> Result<(), ProfileStoreError> {
        panic!("unexpected write")
    }
    async fn save_sandbox_draft(&self, _: u64, _: SandboxProfile) -> Result<(), ProfileStoreError> {
        panic!("unexpected write")
    }
    async fn publish_sandbox_profile(
        &self,
        _: &SandboxProfileId,
        _: u64,
        _: String,
        _: ProfileCapacityBounds,
        _: &dyn PublicValueScanner,
    ) -> Result<SandboxProfileRevision, ProfileStoreError> {
        panic!("unexpected write")
    }
    async fn list_sandbox_profile_revisions(
        &self,
        _: &SandboxProfileId,
        _: &ProfilePageRequest,
    ) -> Result<ProfilePage<SandboxProfileRevision>, ProfileStoreError> {
        panic!("unexpected listing")
    }
    async fn list_sandbox_profiles(
        &self,
        _: Option<&SubjectId>,
        _: bool,
        _: &ProfilePageRequest,
    ) -> Result<ProfilePage<SandboxProfile>, ProfileStoreError> {
        panic!("unexpected listing")
    }
    async fn retire_sandbox_profile(
        &self,
        _: &SandboxProfileId,
        _: &SubjectId,
        _: String,
    ) -> Result<(), ProfileStoreError> {
        panic!("unexpected write")
    }
}

#[derive(Default)]
struct Hierarchy {
    data: InMemorySandboxStore,
    reads: Mutex<Vec<&'static str>>,
}

macro_rules! record_reads {
    ($port:ident, $item:ty, $id:ty, $parent:ty, $get:ident, $create:ident, $save:ident, $list:ident) => {
        #[async_trait::async_trait]
        impl $port for Hierarchy {
            async fn $get(&self, id: &$id) -> Result<Option<$item>, SandboxStoreError> {
                self.reads.lock().unwrap().push(stringify!($get));
                self.data.$get(id).await
            }
            async fn $create(&self, _: $item) -> Result<(), SandboxStoreError> {
                panic!("unexpected creation")
            }
            async fn $save(&self, _: u64, _: $item) -> Result<(), SandboxStoreError> {
                panic!("unexpected update")
            }
            async fn $list(
                &self,
                _: &$parent,
                _: &PageRequest,
            ) -> Result<Page<$item>, SandboxStoreError> {
                panic!("unexpected listing")
            }
        }
    };
}

record_reads!(
    SandboxStore,
    Sandbox,
    SandboxId,
    SubjectId,
    get_sandbox,
    create_sandbox,
    save_sandbox,
    list_sandboxes
);
record_reads!(
    WorkspaceStore,
    Workspace,
    WorkspaceId,
    SandboxId,
    get_workspace,
    create_workspace,
    save_workspace,
    list_workspaces
);
record_reads!(
    AgentStore,
    Agent,
    AgentId,
    SubjectId,
    get_agent,
    create_agent,
    save_agent,
    list_agents
);

fn reader(f: &Fixture) -> Reader<Hierarchy> {
    Reader {
        auth: f.auth.clone(),
        issuer: Some(f.issuer.clone()),
        profiles: Arc::new(Profiles(f.calls.clone())),
        model: Arc::new(Hierarchy::default()),
        defaults: content("tools"),
        baseline: vec![],
        public_choice: false,
        inline: |_, _, _, _, pin| Ok(vec![ServiceId::new(if pin { "repo" } else { "model" })]),
    }
}

#[tokio::test]
async fn unavailable_review_stops_before_the_issuer() {
    use layer1_public::rest::AgentLifecycleProvisioningError;
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    f.auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let mut reader = reader(&f);
    let create: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name":"Agent"})).unwrap();
    reader.inline = |_, _, _, _, _| Err(AgentLifecycleProvisioningError::Invalid(String::new()));
    assert!(reader
        .refusal(&owner, Target::Create(&create))
        .await
        .is_none());
    reader.inline = |_, _, _, _, _| Err(AgentLifecycleProvisioningError::Unavailable);
    let response = reader
        .refusal(&owner, Target::Create(&create))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    reader.issuer = None;
    let response = reader
        .refusal(&owner, Target::Sandbox("published", 1))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(f.calls.lock().unwrap().review_order.is_empty());
}

#[tokio::test]
async fn profile_resolution_precedes_the_issuer() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let access = f.fetch().await;
    f.auth
        .publish_access(&request(), None, access)
        .await
        .unwrap();
    let reader = reader(&f);
    let order = || std::mem::take(&mut f.calls.lock().unwrap().review_order);

    let foreign = SubjectId::new("other");
    for (subject, id, revision) in [
        (&owner, "unavailable", 1),
        (&owner, "published", 0),
        (&foreign, "published", 1),
    ] {
        assert!(reader
            .refusal(subject, Target::Sandbox(id, revision))
            .await
            .is_none());
        assert_eq!(order(), ["profile"]);
    }
    for revision in [2, 3] {
        assert!(reader
            .refusal(&owner, Target::Sandbox("published", revision))
            .await
            .is_none());
        assert_eq!(order(), ["profile", "revision"]);
    }
    assert_eq!(f.calls.lock().unwrap().service_reads, 0);
    let names = reader
        .slugs(&owner, Target::Sandbox("published", 1))
        .await
        .unwrap();
    assert_eq!(names, ["repo", "tools"].map(ServiceId::new));
    assert_eq!(order(), ["profile", "revision"]);

    let refusal = reader
        .refusal(&owner, Target::Sandbox("published", 1))
        .await
        .unwrap();
    assert_eq!(order(), ["profile", "revision", "connections", "renew"]);
    let (status, body) = read_response(refusal).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["services"], json!(["repo"]));
}

#[tokio::test]
async fn owned_parents_resolve_the_sandbox_before_adding_creation_defaults() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let foreign = SubjectId::new("other");
    let reader = reader(&f);
    let mut instance = sandbox("s", "owner");
    instance.credential.reaches = vec![ServiceId::new("repo")];
    let reads = || std::mem::take(&mut *reader.model.reads.lock().unwrap());
    reader.model.data.create_sandbox(instance).await.unwrap();
    let agent = insert_hierarchy(
        &reader.model.data,
        "a",
        "tree",
        "w",
        "s",
        "owner",
        AgentStatus::Ready,
    )
    .await;
    let mut create: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name":"Agent"})).unwrap();
    assert_eq!(
        reader.slugs(&owner, Target::Create(&create)).await.unwrap(),
        ["model", "tools"].map(ServiceId::new)
    );
    assert!(reads().is_empty());
    for (sandbox, workspace, expected) in [
        (Some("s"), None, vec!["get_sandbox"]),
        (None, Some("w"), vec!["get_workspace", "get_sandbox"]),
    ] {
        create.sandbox_id = sandbox.map(str::to_string);
        create.workspace_id = workspace.map(str::to_string);
        assert_eq!(
            reader.slugs(&owner, Target::Create(&create)).await.unwrap(),
            ["repo", "tools"].map(ServiceId::new)
        );
        assert_eq!(reads(), expected);
        assert!(reader
            .slugs(&foreign, Target::Create(&create))
            .await
            .is_none());
        assert_eq!(reads(), [expected[0]]);
    }
    create.sandbox_id = Some("s".into());
    assert!(reader
        .slugs(&owner, Target::Create(&create))
        .await
        .is_none());
    assert!(reads().is_empty());
    assert!(reader
        .slugs(&foreign, Target::Message(&agent.id))
        .await
        .is_none());
    assert_eq!(reads(), ["get_agent"]);
    assert_eq!(
        reader
            .slugs(&owner, Target::Message(&agent.id))
            .await
            .unwrap(),
        [ServiceId::new("repo")]
    );
    assert_eq!(reads(), ["get_agent", "get_sandbox"]);
    assert!(reader
        .refusal(&owner, Target::Message(&agent.id))
        .await
        .is_none());
    assert!(reads().is_empty());
    assert!(f.calls.lock().unwrap().review_order.is_empty());
}

#[tokio::test]
async fn the_reader_lists_only_the_revised_names_before_creation_defaults() {
    use layer2_core::sandbox::{
        store::{SandboxTransaction, SandboxTransactionStore},
        RuntimeBinding, SandboxCredentialAuthority, SandboxEventKind, ServiceConnectionSelection,
    };
    let f = Fixture::new(vec![]).await;
    let reader = reader(&f);
    let owner = request().subject;
    let mut instance = sandbox("s", "owner");
    let repo = ServiceId::new("api-github");
    instance.credential.reaches = vec![ServiceId::new("removed")];
    instance.credential.key_generation = 1;
    instance.credential.delivered = true;
    instance.credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "provider-key".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: "2026-10-05T00:00:00Z".into(),
        grant_fingerprint: "a".repeat(64),
    });
    instance.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-s".into(),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
        boot_id: None,
    });
    instance.lifecycle.runtime_generation_high_water = 1;
    reader
        .model
        .data
        .create_sandbox(instance.clone())
        .await
        .unwrap();
    let expected_revision = instance.revision;
    let revised = instance
        .revise_live_service_access_with_connection(
            &owner,
            std::slice::from_ref(&repo),
            Some(ServiceConnectionSelection {
                service: repo.clone(),
                connection_id: "selected".into(),
            }),
            NOW.into(),
        )
        .unwrap();
    let scope = crate::sandbox::credential_key_scope(&instance);
    assert!(scope.repository.is_none());
    assert_eq!(scope.connection.unwrap().connection_id, "selected");
    assert_eq!(
        scope.consent,
        std::collections::BTreeSet::from([ServiceId::new("selected")])
    );
    reader
        .model
        .data
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision,
            sandbox: Box::new(instance),
            event_at: NOW.into(),
            event: SandboxEventKind::ServiceAccessRevised {
                scope: Box::new(revised),
            },
        })
        .await
        .unwrap();
    let mut create: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name":"Agent"})).unwrap();
    create.sandbox_id = Some("s".into());
    assert_eq!(
        reader.slugs(&owner, Target::Create(&create)).await.unwrap(),
        ["api-github", "tools"].map(ServiceId::new)
    );
    assert_eq!(*reader.model.reads.lock().unwrap(), ["get_sandbox"]);
    assert!(f.calls.lock().unwrap().review_order.is_empty());
}
