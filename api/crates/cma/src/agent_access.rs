//! Owner consent admission, including bounded approvals for a different Sandbox.
use crate::auth::AuthState;
use crate::store::{
    agent_access_requests::{
        ApprovalCatalog, ApprovalSelection, Approver, CatalogAdmission, ConnectionApprovalBinding,
    },
    MongoSandboxStore,
};
use crate::trigger::GITHUB_SERVICE;
use layer2_core::resource_access::{CallerContext, CredentialSource, ResourceActor};
use layer2_core::sandbox::agent_access::{
    AgentAccessError, AgentAccessRequest, AgentAccessRequests, ApprovalCredential,
    GithubConnectionApproval,
};
use layer2_core::sandbox::agent_access_catalog::{
    CatalogLookup, CatalogSearch, RequestableCatalogSource,
};
use layer2_core::sandbox::agent_access_tool::{
    AgentAccessProposal, AgentAccessRequester, AgentAccessToolAdmission,
};
use layer2_core::sandbox::agent_io::{
    AgentAuthorizationRevision, CommandAuthorizationError, PersonalCommandAdmissionAuthority,
};
use layer2_core::sandbox::{SandboxPolicySource, ServiceConnectionSelection};
use layer2_core::trigger_domain::ServiceConnectionError;
use layer2_core::{AgentId, Caller, Capability, ServiceId};

mod approval_consent_policy;
mod catalog_approval;
use std::sync::Arc;

pub(crate) struct AgentAccessService {
    store: Arc<MongoSandboxStore>,
    authority: Arc<dyn PersonalCommandAdmissionAuthority>,
    policy: Arc<dyn SandboxPolicySource>,
    github_approval: Option<GithubApprovalProvider>,
    proxy_auth: Option<Arc<AuthState>>,
    requestable_catalog: Option<Arc<dyn RequestableCatalogSource>>,
    catalog_enabled: bool,
}

struct GithubApprovalProvider {
    auth: Arc<AuthState>,
    broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
}
impl AgentAccessService {
    // formal: blocked — Observe provider consent only when the approval policy requests it. | Arc<dyn PersonalCommandAdmissionAuthority> | The provider call is async trait dispatch. | capture_approval_consent_distinguishes_skipped_and_observed_absent
    async fn capture_approval_consent(
        &self,
        context: &CallerContext,
        credential: &str,
    ) -> Result<Option<Option<[u8; 16]>>, AgentAccessError> {
        if approval_consent_policy::observes_provider_consent(context.credential_source) {
            return self
                .authority
                .owner_service_consent_id(context, credential)
                .await
                .map(Some);
        }
        Ok(None)
    }

    pub(crate) fn new(
        store: Arc<MongoSandboxStore>,
        authority: Arc<dyn PersonalCommandAdmissionAuthority>,
        policy: Arc<dyn SandboxPolicySource>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            authority,
            policy,
            github_approval: None,
            proxy_auth: None,
            requestable_catalog: None,
            catalog_enabled: false,
        })
    }

    pub(crate) fn with_requestable_catalog(
        mut self: Arc<Self>,
        catalog: Arc<dyn RequestableCatalogSource>,
        enabled: bool,
    ) -> Arc<Self> {
        let service = Arc::get_mut(&mut self)
            .expect("catalog configuration precedes request service sharing");
        service.requestable_catalog = Some(catalog);
        service.catalog_enabled = enabled;
        self
    }

    pub(crate) fn with_proxy_approvals(mut self: Arc<Self>, auth: Arc<AuthState>) -> Arc<Self> {
        let service = Arc::get_mut(&mut self).expect("configure before sharing");
        service.proxy_auth = Some(auth);
        self
    }

    pub(crate) fn with_github_approval(
        mut self: Arc<Self>,
        auth: Arc<AuthState>,
        broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("approval configuration precedes request service sharing")
            .github_approval = Some(GithubApprovalProvider { auth, broker });
        self
    }
}
#[async_trait::async_trait]
impl AgentAccessToolAdmission for AgentAccessService {
    fn supports_catalog_lookup(&self) -> bool {
        self.catalog_enabled
    }

    async fn search_catalog(
        &self,
        requester: AgentAccessRequester,
        lookup: CatalogLookup,
    ) -> Result<CatalogSearch, AgentAccessError> {
        lookup.validate()?;
        if !self.catalog_enabled {
            return Err(AgentAccessError::Unavailable);
        }
        let source = self
            .requestable_catalog
            .as_ref()
            .ok_or(AgentAccessError::Unavailable)?;
        let catalog = source.requestable_catalog(&requester.owner, None).await;
        let effective = self
            .store
            .agent_access_effective_services(&requester)
            .await?;
        catalog?.lookup(&lookup, &effective)
    }

    async fn request(
        &self,
        requester: AgentAccessRequester,
        proposal: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        let Some(source) = self
            .requestable_catalog
            .as_ref()
            .filter(|_| self.catalog_enabled)
        else {
            return Ok(self
                .store
                .request_agent_access(requester, proposal)
                .await?
                .view());
        };
        if let Some(record) = self
            .store
            .agent_access_proposal_replay(&requester, &proposal)
            .await?
        {
            return Ok(record.view());
        }
        let effective = self
            .store
            .agent_access_effective_services(&requester)
            .await?;
        let services = proposal
            .services
            .iter()
            .map(ServiceId::new)
            .collect::<Vec<_>>();
        let bindings = if services.iter().all(|service| effective.contains(service)) {
            Ok(Vec::new())
        } else {
            match source.requestable_catalog(&requester.owner, None).await {
                Ok(catalog) => catalog.bind_missing(&services, &effective),
                Err(_) => Err(AgentAccessError::CatalogUnavailable),
            }
        };
        let bindings = match bindings {
            Ok(bindings) => bindings,
            Err(error) => {
                return self
                    .store
                    .agent_access_proposal_replay(&requester, &proposal)
                    .await?
                    .map(|record| record.view())
                    .ok_or(error);
            }
        };
        Ok(self
            .store
            .request_agent_access_with_catalog(
                requester,
                proposal,
                Some(CatalogAdmission {
                    effective,
                    bindings,
                }),
            )
            .await?
            .view())
    }
}
#[async_trait::async_trait]
impl AgentAccessRequests for AgentAccessService {
    async fn list(
        &self,
        caller: &Caller,
        agent: &AgentId,
    ) -> Result<Vec<AgentAccessRequest>, AgentAccessError> {
        require_owner_capability(caller)?;
        let mut requests: Vec<_> = self
            .store
            .list_agent_access_requests(&caller.subject, agent)
            .await?
            .iter()
            .map(|value| value.view())
            .collect();
        let can_choose = |request: &AgentAccessRequest| {
            request.status == layer2_core::sandbox::agent_access::AgentAccessStatus::Pending
                && request
                    .services
                    .iter()
                    .any(|service| service == GITHUB_SERVICE)
        };
        if self.github_approval.is_some() && requests.iter().any(can_choose) {
            let context = self
                .store
                .github_approval_context(&caller.subject, agent)
                .await?;
            for request in requests.iter_mut().filter(|request| can_choose(request)) {
                request.github_approval = Some(context.clone());
            }
        }
        Ok(requests)
    }
    async fn approve(
        &self,
        context: &CallerContext,
        evidence: ApprovalCredential<'_>,
        agent: &AgentId,
        request: &str,
        services: Vec<String>,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        require_owner_capability(&context.caller)?;
        let owner = &context.caller.subject;
        let direct;
        let (approver, personal) = match &evidence {
            ApprovalCredential::Signed(proof) if &proof.owner == owner => (
                proof
                    .key
                    .as_ref()
                    .map_or(Approver::SignedPerson(proof.expires_at), Approver::AgentKey),
                None,
            ),
            ApprovalCredential::Signed(_) => return Err(AgentAccessError::Forbidden),
            ApprovalCredential::Credential(value) => {
                direct = match &self.proxy_auth {
                    Some(auth) => auth.direct_approving_key(context, value)?,
                    None => None,
                };
                match &direct {
                    Some(key) => (Approver::AgentKey(key), None),
                    None => {
                        let authority = self.authority.as_ref();
                        let revision = retained_owner_authority(context, value, authority).await?;
                        (Approver::Owner, Some((*value, revision)))
                    }
                }
            }
        };
        layer2_core::sandbox::agent_access::validate_access_services(&services)?;
        let mut scope = services.iter().map(ServiceId::new).collect::<Vec<_>>();
        scope.sort();
        if scope.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AgentAccessError::Invalid);
        }
        let selection = ApprovalSelection {
            owner,
            agent,
            request,
            scope: &scope,
            approver,
            connection: None,
            binding: None,
            key,
        };
        let check = self.store.agent_access_approval_catalog(&selection).await?;
        check.requires_listed(&services)?;
        let (owner_token, owner_revision) = personal.unzip();
        let authorization = if let Some(revision) = owner_revision {
            revision
        } else {
            self.proxy_auth
                .as_ref()
                .ok_or(AgentAccessError::Forbidden)?
                .approval_owner_authority(context, approver.key(), &scope, check.requested())
                .await?
        };
        let catalog = match self.check_approval_catalog(&selection, check).await? {
            ApprovalCatalog::Replay(record) if owner_token.is_some() => return Ok(record.view()),
            ApprovalCatalog::Replay(_) => None,
            ApprovalCatalog::Pending(catalog, _) => catalog,
        };
        let provider_consent_id = if let Some(credential) = owner_token {
            self.authority
                .confirm_owner_service_scope(context, credential, &services)
                .await?;
            self.capture_approval_consent(context, credential).await?
        } else {
            None
        };
        let baseline = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| AgentAccessError::Unavailable)?
            .baseline_services;
        let record = self
            .store
            .approve_agent_access_with_catalog(
                &selection,
                &baseline,
                authorization,
                catalog,
                provider_consent_id,
            )
            .await?;
        self.store.access_admitted.notify_one();
        Ok(record.view())
    }
    async fn replace_services(
        &self,
        context: &CallerContext,
        credential: &str,
        agent: &AgentId,
        services: Vec<String>,
        expected_services: Vec<String>,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        let authorization =
            retained_owner_authority(context, credential, self.authority.as_ref()).await?;
        self.authority
            .confirm_owner_service_scope(context, credential, &services)
            .await?;
        let provider_consent_id = self.capture_approval_consent(context, credential).await?;
        let baseline = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| AgentAccessError::Unavailable)?
            .baseline_services;
        let record = self
            .store
            .replace_agent_service_access_with_consent(
                &context.caller.subject,
                agent,
                services.into_iter().map(ServiceId::new).collect(),
                expected_services.into_iter().map(ServiceId::new).collect(),
                &baseline,
                authorization,
                key,
                provider_consent_id,
            )
            .await?;
        self.store.access_admitted.notify_one();
        Ok(record.view())
    }
    async fn approve_github_connection(
        &self,
        context: &CallerContext,
        credential: &str,
        agent: &AgentId,
        request: &str,
        mut services: Vec<String>,
        choice: GithubConnectionApproval,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        let provider = self
            .github_approval
            .as_ref()
            .ok_or(AgentAccessError::Unavailable)?;
        let authorization =
            retained_owner_authority(context, credential, self.authority.as_ref()).await?;
        let owner = &context.caller.subject;
        services.sort();
        let scope: Vec<_> = services.iter().cloned().map(ServiceId::new).collect();
        let connection = ServiceConnectionSelection {
            service: ServiceId::new(GITHUB_SERVICE),
            connection_id: choice.user_service_id,
        };
        if !connection.matches_scope(&scope) || services.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AgentAccessError::Invalid);
        }
        let binding = ConnectionApprovalBinding {
            sandbox_id: choice.sandbox_id,
            scope_revision: choice.scope_revision,
            credential_generation: choice.credential_generation,
        };
        let selection = ApprovalSelection {
            owner,
            agent,
            request,
            scope: &scope,
            approver: Approver::Owner,
            connection: Some(&connection),
            binding: Some(&binding),
            key,
        };
        let check = self.store.agent_access_approval_catalog(&selection).await?;
        let catalog = match self.check_approval_catalog(&selection, check).await? {
            ApprovalCatalog::Replay(record) => return Ok(record.view()),
            ApprovalCatalog::Pending(catalog, _) => catalog,
        };
        let other_services: Vec<_> = services
            .iter()
            .filter(|service| service.as_str() != GITHUB_SERVICE)
            .cloned()
            .collect();
        if !other_services.is_empty() {
            self.authority
                .confirm_owner_service_scope(context, credential, &other_services)
                .await?;
        }
        let (_, token) = provider
            .auth
            .retained_owner_service_authority(owner, &authorization)
            .await
            .map_err(|error| match error {
                CommandAuthorizationError::Unavailable => AgentAccessError::Unavailable,
                CommandAuthorizationError::Revoked | CommandAuthorizationError::RenewalRequired => {
                    AgentAccessError::OwnerAuthorityRequired
                }
            })?;
        provider
            .broker
            .verify_github_repo_token(&token, &connection.connection_id)
            .await
            .map_err(github_proof_error)?;
        let provider_consent_id = self.capture_approval_consent(context, credential).await?;
        let baseline = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| AgentAccessError::Unavailable)?
            .baseline_services;
        let record = self
            .store
            .approve_agent_access_with_catalog(
                &selection,
                &baseline,
                authorization,
                catalog,
                provider_consent_id,
            )
            .await?;
        self.store.access_admitted.notify_one();
        Ok(record.view())
    }
    async fn deny(
        &self,
        caller: &Caller,
        agent: &AgentId,
        request: &str,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        require_owner_capability(caller)?;
        Ok(self
            .store
            .deny_agent_access(&caller.subject, agent, request, key)
            .await?
            .view())
    }
}
pub(crate) fn github_proof_error(error: ServiceConnectionError) -> AgentAccessError {
    match error {
        ServiceConnectionError::NotFound | ServiceConnectionError::Refused => {
            AgentAccessError::ServiceConnectionRequired
        }
        ServiceConnectionError::Unavailable(_) | ServiceConnectionError::Malformed(_) => {
            AgentAccessError::Unavailable
        }
    }
}

async fn retained_owner_authority(
    context: &CallerContext,
    credential: &str,
    authority: &dyn PersonalCommandAdmissionAuthority,
) -> Result<AgentAuthorizationRevision, AgentAccessError> {
    require_owner_capability(&context.caller)?;
    // Both transports require direct owner attribution and exact custody.
    if !context.validate_principal()
        || !matches!(
            context.credential_source,
            CredentialSource::Retained
                | CredentialSource::Independent {
                    expires_at: Some(_)
                }
        )
        || !matches!(
            &context.actor,
            ResourceActor::Human { subject }
                | ResourceActor::Api { subject, delegation_id: None }
                if subject == &context.caller.subject
        )
    {
        return Err(AgentAccessError::Forbidden);
    }
    authority
        .owner_service_access_authority(context, credential)
        .await
        .map_err(|error| match error {
            CommandAuthorizationError::Revoked => {
                if matches!(
                    context.credential_source,
                    CredentialSource::Independent { .. }
                ) {
                    AgentAccessError::OwnerAuthorityRequired
                } else {
                    AgentAccessError::Forbidden
                }
            }
            CommandAuthorizationError::RenewalRequired => AgentAccessError::OwnerAuthorityRequired,
            CommandAuthorizationError::Unavailable => AgentAccessError::Unavailable,
        })
}
fn require_owner_capability(caller: &Caller) -> Result<(), AgentAccessError> {
    caller
        .authorization
        .allows(Capability::UseOwnSandboxes)
        .then_some(())
        .ok_or(AgentAccessError::Forbidden)
}

#[cfg(test)]
#[path = "agent_access_tests.rs"]
mod tests;
