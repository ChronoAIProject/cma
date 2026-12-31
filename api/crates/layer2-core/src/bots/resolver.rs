use super::{BotError, BotProfiles, CreateBot};
use crate::{
    profiles::SandboxProfileContent, sandbox::agent_io::ApprovalOrigin, ServiceId, SubjectId,
};
use std::sync::Arc;

/// A provider checks the deciding key against the owner's current service routes.
#[async_trait::async_trait]
pub trait BotScopeAuthority: Send + Sync {
    async fn check_bot_scope(
        &self,
        owner: &SubjectId,
        login: &str,
        key_id: &str,
        services: &[ServiceId],
        requested: &[String],
    ) -> Result<(), BotError>;
}

#[derive(Default)]
pub struct BotCreationScope {
    pub(super) authority: Option<Arc<dyn BotScopeAuthority>>,
    pub(super) baseline: Vec<ServiceId>,
}

impl BotCreationScope {
    /// Check the resolved Sandbox before any private profiles or Bot are written.
    pub async fn authorize(
        &self,
        owner: &SubjectId,
        login: Option<&str>,
        sandbox: &SandboxProfileContent,
    ) -> Result<(), BotError> {
        let Some(ApprovalOrigin::AgentKey { id, sha256 }) = ApprovalOrigin::current() else {
            return Ok(());
        };
        let (Some(key), Some(_), Some(login)) = (id, sha256, login) else {
            return Err(BotError::Forbidden);
        };
        let services = crate::event_workers::projection::sandbox_services(sandbox)?;
        let requested = services
            .iter()
            .filter(|service| !self.baseline.contains(service))
            .map(|service| service.as_str().to_owned())
            .collect::<Vec<_>>();
        self.authority
            .as_ref()
            .ok_or(BotError::Unavailable)?
            .check_bot_scope(owner, login, &key, &services, &requested)
            .await
    }
}

#[async_trait::async_trait]
pub trait BotProfileResolver: Send + Sync {
    async fn resolve(
        &self,
        owner: &SubjectId,
        request: &CreateBot,
    ) -> Result<BotProfiles, BotError>;
    async fn resolve_for_owner(
        &self,
        owner: &crate::resource_access::ResourceOwner,
        request: &CreateBot,
    ) -> Result<BotProfiles, BotError> {
        self.resolve(super::authority::owner_subject(owner), request)
            .await
    }
}
/// Resolves the user-facing inline consumer configuration into immutable,
/// private profile revisions. The implementation lives in the CMA composition
/// because image authority and profile materialization are service concerns.
#[async_trait::async_trait]
pub trait BotInlineProfileResolver: Send + Sync {
    async fn resolve_inline(
        &self,
        owner: &SubjectId,
        request: &CreateBot,
        delegated_credential: Option<&str>,
        idempotency_key: &str,
        scope: &BotCreationScope,
    ) -> Result<BotProfiles, BotError>;
}
