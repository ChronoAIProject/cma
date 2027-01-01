//! Limited consent-request capabilities, separate from all NyxID credentials.
use std::sync::Arc;

use layer2_core::sandbox::{AgentCreationProvenance, RuntimeBinding};
use layer2_core::AgentId;
use layer3_adapter::hosted::{
    HostedAccessToolBinding, HostedAccessToolSource, NumberedAccessToolOpen,
};
use layer3_adapter::{AdapterError, AgentOpenRequest, RuntimeHandle};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_duplicate_key, is_transient, read_record,
    record_bson, start_transaction, CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::AuthEncryptionKey;

mod authenticator;
mod commit_receipt;
#[cfg(test)]
mod contention_tests;
mod execution;
mod execution_parent;
#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod migration_tests;
mod numbered;
mod operations;
mod origins;
mod records;
mod setup_fast;
#[cfg(test)]
pub(in crate::store) mod tests;
mod transport;
#[cfg(test)]
mod transport_tests;
mod validation;
use numbered::NumberedOpen;
pub(super) use origins::AccessRecordAuthority;
use records::{OpenRecord, Scope};

pub(super) const COLLECTION: &str = "agent_access_tools";

pub(super) async fn ensure_indexes(
    tools: &Collection<Document>,
) -> std::result::Result<(), layer2_core::StoreError> {
    super::schema::startup_indexes(
        tools,
        [IndexModel::builder()
            .keys(doc! {"agent_id": 1, "record.conversation": 1})
            .build()],
    )
    .await
    .map_err(|error| super::sandbox_mongo::unavailable("Agent access tool index", error))
}

/// This identity can request consent only. Owner approval remains a separate
/// authenticated command; never treat this as authority to change any grant.
pub(crate) use layer2_core::sandbox::agent_access_tool::AgentAccessRequester as AuthenticatedAgentAccess;

pub(crate) struct MongoAgentAccessToolSource {
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    store: Arc<MongoSandboxStore>,
    records: Arc<AccessRecordAuthority>,
    operation_deadline: std::time::Duration,
}

impl MongoAgentAccessToolSource {
    pub(crate) fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("tool standing configured before sharing")
            .standing = standing;
        self
    }

    #[cfg(test)]
    pub(super) fn with_operation_deadline(
        mut self: Arc<Self>,
        operation_deadline: std::time::Duration,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("tool deadline configured before sharing")
            .operation_deadline = operation_deadline;
        self
    }
    async fn require_owner_available(&self, owner: &layer2_core::SubjectId) -> Result<()> {
        if self
            .standing
            .erasing(owner)
            .await
            .map_err(|_| Error::Unavailable)?
        {
            return Err(Error::Erasing);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn new(
        store: Arc<MongoSandboxStore>,
        public_origin: &str,
        encryption: &AuthEncryptionKey,
    ) -> std::result::Result<Arc<Self>, String> {
        Self::with_retained_origins(store, public_origin, &[], encryption)
    }

    pub(crate) async fn authenticate(
        &self,
        capability: &str,
    ) -> layer3_adapter::Result<AuthenticatedAgentAccess> {
        if !records::valid_capability(capability) {
            return Err(refused());
        }
        match self.run(Operation::Authenticate(capability)).await? {
            Outcome::Authenticated(identity) => Ok(*identity),
            _ => unreachable!("authentication returns an identity"),
        }
    }

    /// Bootstrap/discovery only: no conversation identity or mutation authority
    /// is returned before ACP has finished opening and publishing the session.
    pub(crate) async fn authenticate_setup(&self, capability: &str) -> layer3_adapter::Result<()> {
        if !records::valid_capability(capability) {
            return Err(refused());
        }
        self.run(Operation::Setup(capability)).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl HostedAccessToolSource for MongoAgentAccessToolSource {
    async fn resolve(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> layer3_adapter::Result<Option<HostedAccessToolBinding>> {
        match self
            .run(Operation::Resolve(runtime, request, authority_fence, None))
            .await?
        {
            Outcome::Resolved(binding) => Ok(binding),
            _ => unreachable!("resolve returns a binding"),
        }
    }

    async fn resolve_numbered(
        &self,
        runtime: &RuntimeHandle,
        open: &NumberedAccessToolOpen<'_>,
    ) -> layer3_adapter::Result<Option<HostedAccessToolBinding>> {
        match self
            .run(Operation::Resolve(
                runtime,
                open.attachment,
                open.authority_fence,
                Some(NumberedOpen::from(open)),
            ))
            .await?
        {
            Outcome::Resolved(binding) => Ok(binding),
            _ => unreachable!("resolve returns a binding"),
        }
    }

    async fn confirm_numbered_open(
        &self,
        binding: &HostedAccessToolBinding,
        open: &NumberedAccessToolOpen<'_>,
        conversation: &str,
    ) -> layer3_adapter::Result<()> {
        let (_, slot, request_hash, fence) = binding.scope();
        if !validation::valid_conversation(conversation)
            || slot != &open.attachment.options.slot
            || request_hash != open.attachment.request_sha256
            || fence != open.authority_fence
        {
            return Err(refused());
        }
        self.run(Operation::Confirm(
            binding,
            conversation,
            Some(NumberedOpen::from(open)),
        ))
        .await?;
        Ok(())
    }

    async fn prepare_transport(
        &self,
        binding: &HostedAccessToolBinding,
        origin: &str,
        conversation: &str,
        operation_sequence: u64,
    ) -> layer3_adapter::Result<HostedAccessToolBinding> {
        match self
            .run(Operation::Transport(
                binding,
                Some(origin),
                conversation,
                operation_sequence,
            ))
            .await?
        {
            Outcome::Resolved(Some(binding)) => Ok(binding),
            _ => unreachable!("transport returns a binding"),
        }
    }

    async fn confirm_transport(
        &self,
        binding: &HostedAccessToolBinding,
        conversation: &str,
        operation_sequence: u64,
    ) -> layer3_adapter::Result<()> {
        self.run(Operation::Transport(
            binding,
            None,
            conversation,
            operation_sequence,
        ))
        .await?;
        Ok(())
    }

    async fn confirm_open(
        &self,
        binding: &HostedAccessToolBinding,
        conversation: &str,
    ) -> layer3_adapter::Result<()> {
        if !validation::valid_conversation(conversation) {
            return Err(refused());
        }
        self.run(Operation::Confirm(binding, conversation, None))
            .await?;
        Ok(())
    }
}

enum Operation<'a> {
    Resolve(
        &'a RuntimeHandle,
        &'a AgentOpenRequest,
        u64,
        Option<NumberedOpen>,
    ),
    Confirm(&'a HostedAccessToolBinding, &'a str, Option<NumberedOpen>),
    Transport(&'a HostedAccessToolBinding, Option<&'a str>, &'a str, u64),
    Authenticate(&'a str),
    Setup(&'a str),
}

impl Operation<'_> {
    fn agent_id(&self) -> Option<AgentId> {
        match self {
            Self::Resolve(_, request, _, _) => Some(AgentId(request.options.slot.0.clone())),
            Self::Confirm(binding, _, _) | Self::Transport(binding, ..) => {
                Some(AgentId(binding.scope().1 .0.clone()))
            }
            Self::Authenticate(_) | Self::Setup(_) => None,
        }
    }

    fn diagnostic(&self, stage: &'static str, category: &'static str, attempt: usize) {
        let (operation, agent_id) = match self {
            Self::Resolve(_, request, _, _) => ("resolve", Some(request.options.slot.as_str())),
            Self::Confirm(binding, _, _) => ("confirm_open", Some(binding.scope().1.as_str())),
            Self::Transport(binding, _, _, _) => ("transport", Some(binding.scope().1.as_str())),
            Self::Authenticate(_) => ("authenticate", None),
            Self::Setup(_) => ("setup", None),
        };
        // Bearer-only operations have no safe Agent identity at this boundary.
        // Never log their input, bindings, driver text or stored documents.
        if let Some(agent_id) = agent_id {
            tracing::warn!(
                operation,
                stage,
                category,
                attempt = attempt + 1,
                agent_id,
                "Agent access tool authority transaction did not complete"
            );
        } else {
            tracing::warn!(
                operation,
                stage,
                category,
                attempt = attempt + 1,
                "Agent access tool authority transaction did not complete"
            );
        }
    }
}

fn driver_category(error: &mongodb::error::Error) -> &'static str {
    if error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        "unknown_commit"
    } else if is_transient(error) {
        "transient_transaction"
    } else if is_duplicate_key(error) {
        "duplicate_key"
    } else {
        "driver_failure"
    }
}

enum Outcome {
    Resolved(Option<HostedAccessToolBinding>),
    Confirmed,
    Authenticated(Box<AuthenticatedAgentAccess>),
}
enum Error {
    Erasing,
    Refused,
    StartupCredentialRotationPending,
    Unavailable,
    Driver(mongodb::error::Error),
}
impl From<mongodb::error::Error> for Error {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}
impl From<super::resource_access::ReadError> for Error {
    fn from(value: super::resource_access::ReadError) -> Self {
        match value {
            super::resource_access::ReadError::Driver(error) => Self::Driver(error),
            super::resource_access::ReadError::Domain(_) => Self::Refused,
        }
    }
}
impl From<super::agent_admission::helper_error::HelperError> for Error {
    fn from(value: super::agent_admission::helper_error::HelperError) -> Self {
        match value {
            super::agent_admission::helper_error::HelperError::Driver(error) => Self::Driver(error),
            super::agent_admission::helper_error::HelperError::Domain(_) => Self::Refused,
        }
    }
}
impl From<super::agent_ownership::FenceError> for Error {
    fn from(value: super::agent_ownership::FenceError) -> Self {
        match value {
            super::agent_ownership::FenceError::Driver(error) => Self::Driver(error),
            super::agent_ownership::FenceError::Domain(_) => Self::Refused,
        }
    }
}
type Result<T> = std::result::Result<T, Error>;
fn refused() -> AdapterError {
    AdapterError::Rejected("Agent access tool authority does not match".into())
}
fn unavailable<T>(_: T) -> AdapterError {
    AdapterError::Unavailable("Agent access tool authority storage is unavailable".into())
}
