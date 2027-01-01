//! Shared in-memory bindings with a custody that never leaves the test.

use super::*;
use crate::profiles::{
    content_digest, store::InMemoryProfileStore, AgentProvider, ProfileCapacityBounds,
};
use crate::resource_access::*;
use crate::sandbox::agent_io::{AgentCommandPolicy as _, *};
use crate::sandbox::store::{
    AgentStore, InMemorySandboxStore, SandboxMutationGuard, SandboxStore, WorkspaceStore,
};
use crate::sandbox::*;
use crate::{Authorization, Caller, Capability, CoreError, SandboxId, ServiceId, SubjectId};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

pub struct Registry;
#[async_trait::async_trait]
impl AgentRuntimeRegistry for Registry {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Err(AgentRuntimeError::NotFound)
    }
    async fn fence(&self, _: &crate::AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}
pub struct Custody {
    pub store: Arc<InMemorySandboxStore>,
    pub keys: Mutex<HashMap<SandboxId, String>>,
    pub values: Mutex<HashMap<SandboxId, ProvidedCredential>>,
}
#[async_trait::async_trait]
impl BindingCredentialCustody for Custody {
    fn validate(&self, key: &ProvidedCredential) -> Result<(), CoreError> {
        if key.expose().starts_with("nyx_") {
            Ok(())
        } else {
            Err(CoreError::InvalidRequest(
                "invalid test credential format".into(),
            ))
        }
    }

    async fn retain(
        &self,
        _: &SandboxId,
        _: &SubjectId,
        _: &[ServiceId],
        _: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        unreachable!()
    }
    async fn retain_binding(
        &self,
        binding: &ProviderBinding,
        key: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        binding.require_credential_admission(key)?;
        assert_eq!(
            self.store
                .binding(&binding.binding_id)
                .await
                .unwrap()
                .as_ref(),
            Some(binding)
        );
        self.keys
            .lock()
            .unwrap()
            .insert(binding.sandbox_id.clone(), key.sha256());
        self.values
            .lock()
            .unwrap()
            .insert(binding.sandbox_id.clone(), key.clone());
        Ok(())
    }
    async fn recover_binding(
        &self,
        binding: &ProviderBinding,
    ) -> Result<ProviderBinding, CoreError> {
        let key = self
            .values
            .lock()
            .unwrap()
            .get(&binding.sandbox_id)
            .cloned()
            .ok_or_else(|| CoreError::InvalidState("missing custody".into()))?;
        self.retry_recovered_binding(binding, &key).await
    }
    async fn retry_recovered_binding(
        &self,
        binding: &ProviderBinding,
        key: &ProvidedCredential,
    ) -> Result<ProviderBinding, CoreError> {
        if self
            .store
            .binding(&binding.binding_id)
            .await
            .unwrap()
            .as_ref()
            != Some(binding)
            || self.keys.lock().unwrap().get(&binding.sandbox_id) != Some(&key.sha256())
        {
            return Err(CoreError::InvalidState("retry authority changed".into()));
        }
        let sandbox = self
            .store
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .ok_or_else(|| CoreError::InvalidState("missing sandbox".into()))?;
        let workspace = self
            .store
            .get_workspace(&binding.workspace_id)
            .await
            .unwrap()
            .ok_or_else(|| CoreError::InvalidState("missing workspace".into()))?;
        let next =
            binding.retry_recovered_hierarchy(&sandbox, &workspace, key, crate::now_rfc3339())?;
        self.store
            .save_binding(Some(binding.revision), next.clone())
            .await
            .map_err(|_| CoreError::InvalidState("retry changed".into()))?;
        Ok(next)
    }
    async fn forget_binding(
        &self,
        binding: &ProviderBinding,
        id: &SandboxId,
    ) -> Result<(), CoreError> {
        binding.require_credential_retirement(id)?;
        self.keys.lock().unwrap().remove(id);
        self.values.lock().unwrap().remove(id);
        Ok(())
    }
}
pub struct Fixture {
    pub service: Arc<BindingService>,
    pub store: Arc<InMemorySandboxStore>,
    pub profiles: Arc<InMemoryProfileStore>,
    pub custody: Arc<Custody>,
    pub caller: Caller,
    pub key: ProvidedCredential,
}
pub fn profile(prompt: &str) -> serde_json::Value {
    json!({ "schema_version":1,
        "metadata":{"name":"binding-service", "owner":{"kind":"human", "subject":"owner"}, "provider":"registered"},
        "model":{"access":"managed", "service":AgentProvider::default().connection_services().managed,
            "api_type":"supported", "model":"test", "thinking_effort":"medium"},
        "permission":{"action_mode":"guarded"}, "context":{"system_prompt":prompt},
        "environment":{"size":{"cpu_cores":1,"memory_gib":2},"workspace":{"type":"directory","name":"project"}}
    })
}
pub fn fixture() -> Fixture {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let custody = Arc::new(Custody {
        store: store.clone(),
        keys: Mutex::new(HashMap::new()),
        values: Mutex::new(HashMap::new()),
    });
    let policy = SandboxPolicy {
        baseline_services: vec![
            ServiceId::new("baseline"),
            ServiceId::new(AgentProvider::default().connection_services().managed),
        ],
        ..Default::default()
    };
    // A binding must not require an unrelated interactive owner's refresh token.
    let prerequisite = Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired);
    let resources = BindingResources {
        sandboxes: SandboxService::new(
            store.clone(),
            profiles.clone(),
            policy.clone(),
            prerequisite.clone(),
        ),
        workspaces: WorkspaceService::new(store.clone(), profiles.clone())
            .with_connections(prerequisite.clone()),
        agents: AgentService::new(
            store.clone(),
            profiles.clone(),
            Arc::new(Registry),
            crate::RuntimeCapabilities::new([crate::RuntimeCapability::Conversation]),
        )
        .with_connections(prerequisite),
    };
    let service = BindingService::new(
        store.clone(),
        resources,
        custody.clone(),
        BindingPolicy {
            provider: AgentProvider::default(),
            supported_model_api: "supported".into(),
            bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8000,
                min_memory_mib: 512,
                max_memory_mib: 16384,
            },
            sandbox: Arc::new(policy),
        },
    );
    Fixture {
        service,
        store,
        profiles,
        custody,
        caller: Caller::new(
            SubjectId::new("manager"),
            Authorization::new([
                Capability::ManageGatewayRecords,
                Capability::ManageProviderBindings,
            ]),
        ),
        key: ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap(),
    }
}
impl Fixture {
    pub async fn put(&self, id: &str, prompt: &str) -> ProviderBinding {
        let profile = profile(prompt);
        let digest = format!("sha256:{}", content_digest(&profile).unwrap());
        self.service
            .put(&self.caller, id, profile, &digest, &self.key)
            .await
            .unwrap()
    }
    pub async fn binding(&self) -> ProviderBinding {
        self.service
            .read(&self.caller, "binding-one")
            .await
            .unwrap()
    }
    pub async fn ready(&self) -> ProviderBinding {
        self.ready_with_tool_endpoint(None).await
    }
    pub async fn ready_with_tool_endpoint(&self, endpoint: Option<String>) -> ProviderBinding {
        self.ready_with_profile(profile("Original instruction"), endpoint)
            .await
    }
    pub async fn ready_with_profile(
        &self,
        profile: serde_json::Value,
        endpoint: Option<String>,
    ) -> ProviderBinding {
        let digest = format!("sha256:{}", content_digest(&profile).unwrap());
        let binding = self
            .service
            .put_with_tool_endpoint(
                &self.caller,
                "binding-one",
                profile,
                &digest,
                &self.key,
                endpoint,
            )
            .await
            .unwrap();
        self.finish_binding_setup(binding).await
    }

    pub async fn finish_binding_setup(&self, binding: ProviderBinding) -> ProviderBinding {
        self.service.reconcile_binding(&binding).await.unwrap();
        let mut sandbox = self
            .store
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let revision = sandbox.revision;
        sandbox.status = SandboxStatus::Active;
        sandbox.work = SandboxWorkState::settled(crate::now_rfc3339());
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;
        sandbox.credential.current = Some(SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: format!("provided-{}", binding.key_sha256),
            provider_state_version: 1,
            issued_at: crate::now_rfc3339(),
            expires_at: String::new(),
            grant_fingerprint: content_digest(&sandbox.credential.reaches).unwrap(),
        });
        sandbox.revision += 1;
        self.store.save_sandbox(revision, sandbox).await.unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let binding = self
            .service
            .read(&self.caller, &binding.binding_id)
            .await
            .unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let mut workspace = self
            .store
            .get_workspace(&binding.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let revision = workspace.revision;
        workspace.status = WorkspaceStatus::Ready;
        workspace.resolved_commit = Some("a".repeat(40));
        let ready_at = crate::now_rfc3339();
        workspace.ready_at = Some(ready_at.clone());
        workspace.work = WorkspaceWorkState::new(ready_at);
        workspace.revision += 1;
        self.store
            .save_workspace(revision, workspace)
            .await
            .unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let binding = self
            .service
            .read(&self.caller, &binding.binding_id)
            .await
            .unwrap();
        assert_eq!(binding.state, BindingState::Ready);
        binding
    }
}

pub fn context(principal: &BindingPrincipal) -> CallerContext {
    CallerContext {
        credential_source: CredentialSource::Binding,
        caller: principal.caller(),
        credential: CredentialContext {
            issuer: "binding:local".into(),
            subject: principal.owner().clone(),
            credential_id: principal.key_sha256().into(),
        },
        actor: ResourceActor::Api {
            subject: principal.owner().clone(),
            delegation_id: None,
        },
        memberships: vec![],
    }
}

pub async fn ready_conversation(f: &Fixture, binding: &ProviderBinding) -> BindingConversation {
    let (mut conversation, _) = f
        .service
        .ensure_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
        .await
        .unwrap();
    f.service
        .reconcile_conversation(binding, &conversation)
        .await
        .unwrap();
    let revision = conversation.revision;
    conversation.state = BindingConversationState::Ready;
    conversation.revision += 1;
    f.store
        .save_binding_conversation(binding.revision, Some(revision), conversation.clone())
        .await
        .unwrap();
    conversation
}

pub struct LocalAuthority(pub Arc<BindingAccessService>);
#[async_trait::async_trait]
impl OrganizationAuthority for LocalAuthority {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("binding authority is local")
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("binding authority is local")
    }
}
#[async_trait::async_trait]
impl AgentCommandAdmissionAuthority for LocalAuthority {
    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        _: &str,
        _: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        Ok(self
            .0
            .authenticate(&context.credential.credential_id)
            .await
            .unwrap()
            .unwrap()
            .command_authority())
    }
}

/// An admissible command of this binding, as its admission would reserve it.
pub async fn request(
    f: &Fixture,
    bindings: &Arc<BindingAccessService>,
    access: &ResourceAccessService,
    key: &str,
) -> CommandReservation {
    let principal = bindings
        .authenticate(&f.key.sha256())
        .await
        .unwrap()
        .unwrap();
    let proof = bindings
        .resolve(&principal, "scoped-conversation")
        .await
        .unwrap();
    let target = ResourceTarget::Agent {
        agent_id: proof.conversation.agent_id.clone(),
    };
    let held = access
        .authorize(
            &context(&principal),
            None,
            &target,
            ResourceCapability::Interact,
            AccessPurpose::Read,
        )
        .await
        .unwrap();
    let command = AgentCommand::message("binding input");
    let now = std::time::SystemTime::now();
    CommandReservation {
        binding: held.binding_authority().cloned(),
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: crate::ids::AgentCommandId::generate(),
            agent_id: proof.conversation.agent_id,
            owner: held.snapshot.scope(&target).unwrap().owner,
            actor: context(&principal).actor,
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: "binding-test".into(),
            },
            correlation_id: "binding-test".into(),
            request_fingerprint: command.fingerprint().unwrap(),
            authorization: principal.command_authority(),
            command,
        },
        key_sha256: command_key_digest(key).unwrap(),
        response_id: Some(crate::ids::AgentResponseId::generate()),
        admitted_at: crate::rfc3339_at(now),
        queue_deadline: crate::rfc3339_at(now + std::time::Duration::from_secs(300)),
        queue_capacity: 4,
        expected_agent_revision: held.snapshot.lineage.agent.as_ref().unwrap().revision,
        parent: SandboxMutationGuard::capture(&held.snapshot.lineage.sandbox),
        policy: held.snapshot.fence(),
        authority_deadline: None,
        admission_audit: Some(
            held.authorization_audit(
                &context(&principal).actor,
                &target,
                ResourceCapability::Interact,
            )
            .unwrap(),
        ),
    }
}

/// Give the message of a reservation an external event.
pub fn attach(request: &mut CommandReservation) {
    let AgentCommand::Message { input, .. } = &mut request.envelope.command else {
        unreachable!()
    };
    input.content.push(AgentContent::ExternalEvent {
        context: ExternalEventContext {
            provider_conversation_id: None,
            source_id: "source".into(),
            conversation_id: "scoped-conversation".into(),
            event_id: "event".into(),
            reference: "sealed-reference".into(),
            payload: json!({"body":"x".repeat(300_000), "nested":{"keep":true}}),
        },
    });
    request.envelope.request_fingerprint = request.envelope.command.fingerprint().unwrap();
}

/// End the Agent of a conversation and mark it as deleted.
pub async fn delete(f: &Fixture, mapping: &BindingConversation) {
    let mut agent = f.store.get_agent(&mapping.agent_id).await.unwrap().unwrap();
    let revision = agent.revision;
    agent
        .transition(
            AgentStatus::Stopped,
            crate::now_rfc3339(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    f.store.save_agent(revision, agent.clone()).await.unwrap();
    let revision = agent.revision;
    agent
        .transition(AgentStatus::Deleted, crate::now_rfc3339(), None)
        .unwrap();
    agent.work = crate::sandbox::AgentWorkState::settled(crate::now_rfc3339());
    f.store.save_agent(revision, agent).await.unwrap();
}
pub fn reset_request(
    binding: &ProviderBinding,
    mapping: &BindingConversation,
    key: &str,
) -> ConversationResetRequest {
    ConversationResetRequest {
        binding_id: binding.binding_id.clone(),
        idempotency_binding_id: binding.binding_id.clone(),
        conversation_id: "scoped-conversation".into(),
        expected_agent_id: mapping.agent_id.clone(),
        owner: binding.resource_owner(),
        manager: binding.manager.clone(),
        operation_id: content_digest(&key).unwrap(),
        request_digest: content_digest(&(key, mapping.agent_id.as_str())).unwrap(),
    }
}
pub async fn ready_successor(f: &Fixture, mapping: &BindingConversation) -> BindingConversation {
    let binding = f.binding().await;
    f.service
        .reconcile_conversation(&binding, mapping)
        .await
        .unwrap();
    let mut ready = mapping.clone();
    ready.state = BindingConversationState::Ready;
    ready.revision += 1;
    f.store
        .save_binding_conversation(binding.revision, Some(mapping.revision), ready.clone())
        .await
        .unwrap();
    ready
}
