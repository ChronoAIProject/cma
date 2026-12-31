use super::{authorized::access_error, *};
use crate::account_deletion::OpeningAccountStanding;
use crate::resource_access::{AccessPurpose, AuthorizedResource, CallerContext};
use cma_conversation_domain::read_admission::{
    admits_agent_reader, approval_answer, ApprovalAnswer, ApprovalSender, ReaderCapabilities,
};

impl AgentReadService {
    pub(super) async fn authorized(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, AgentReadError> {
        self.authorized_initial(context, credential, id, capability, None, None)
            .await
    }

    pub(super) async fn authorized_with_opening_standing(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, AgentReadError> {
        self.authorized_initial(context, credential, id, capability, None, opening)
            .await
    }

    pub(super) async fn authorized_detail_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
        runtime: crate::RuntimeCapability,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, AgentReadError> {
        self.authorized_initial(context, credential, id, capability, Some(runtime), opening)
            .await
    }

    async fn authorized_initial(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
        capability: ResourceCapability,
        runtime: Option<crate::RuntimeCapability>,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, AgentReadError> {
        let allows = |capability| context.caller.authorization.allows(capability);
        if !admits_agent_reader(ReaderCapabilities {
            own_sandboxes: allows(Capability::UseOwnSandboxes),
            binding_conversations: allows(Capability::UseBindingConversations),
            read_all: allows(Capability::ReadAllSandboxes),
            control_any: allows(Capability::ControlAnySandbox),
        }) {
            return Err(AgentReadError::Forbidden);
        }
        let access = self.access.as_ref().ok_or_else(|| {
            AgentReadError::Unavailable("resource access service is not composed".into())
        })?;
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        match (runtime, opening) {
            (Some(runtime), opening) => {
                access
                    .authorize_agent_projection(
                        context, credential, &target, capability, runtime, opening,
                    )
                    .await
            }
            (None, Some(opening)) => {
                access
                    .authorize_with_opening_standing(
                        context, credential, &target, capability, opening,
                    )
                    .await
            }
            (None, None) => {
                access
                    .authorize(
                        context,
                        credential,
                        &target,
                        capability,
                        AccessPurpose::Read,
                    )
                    .await
            }
        }
        .map_err(access_error)
    }
}

impl AgentReadService {
    /// Check the origin before any adapter can replay an earlier answer or
    /// reserve an operation key. New commands recheck in the write transaction.
    pub async fn check_approval_origin(
        &self,
        caller: &Caller,
        resource: Option<(&CallerContext, Option<&str>)>,
        id: &AgentId,
    ) -> Result<(), super::super::agent_io::CommandAdmissionError> {
        use super::super::agent_io::{ApprovalOrigin, CommandLedgerError as Error};
        use crate::resource_access::CredentialSource;
        let origin = ApprovalOrigin::current();
        let sender = match &origin {
            Some(ApprovalOrigin::Person) => ApprovalSender::Person,
            Some(ApprovalOrigin::AgentKey { id: Some(_), .. }) => ApprovalSender::KnownKey,
            Some(ApprovalOrigin::AgentKey { id: None, .. }) => ApprovalSender::UnknownKey,
            None => ApprovalSender::Unnamed,
        };
        let retained = resource
            .is_none_or(|(context, _)| context.credential_source == CredentialSource::Retained);
        let (key, hash) = match (approval_answer(sender, retained), origin) {
            (ApprovalAnswer::Accept, _) => return Ok(()),
            (
                ApprovalAnswer::CheckKey,
                Some(ApprovalOrigin::AgentKey {
                    id: Some(key),
                    sha256,
                }),
            ) => (key, sha256),
            _ => return Err(Error::ApprovalRequiresExternalCaller.into()),
        };
        let sandbox = if let (Some(access), Some((context, credential))) = (&self.access, resource)
        {
            access
                .authorize(
                    context,
                    credential,
                    &ResourceTarget::Agent {
                        agent_id: id.clone(),
                    },
                    ResourceCapability::ResolveApproval,
                    AccessPurpose::Mutation {
                        started_at: std::time::SystemTime::now(),
                    },
                )
                .await?
                .snapshot
                .lineage
                .sandbox
                .id
        } else {
            self.read(caller, id)
                .await
                .map_err(|error| match error {
                    AgentReadError::Forbidden | AgentReadError::NotFound => Error::NotFound,
                    _ => Error::Unavailable,
                })?
                .sandbox_id
        };
        if !self
            .store
            .approval_key_allowed(&sandbox, &key, hash.as_deref())
            .await
            .map_err(|_| Error::Unavailable)?
        {
            return Err(Error::ApprovalRequiresExternalCaller.into());
        }
        Ok(())
    }
}
