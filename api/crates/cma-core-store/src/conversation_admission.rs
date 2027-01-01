//! Admit one write to a conversation under the current authority of its writer and its Sandbox.

use std::future::Future;

use layer2_core::{
    agent_ownership::execution_authority,
    resource_access::{ResourceAccessSnapshot, ResourceTarget},
    sandbox::{
        agent_io::InterruptBindReject,
        binding::BindingConversationAuthority,
        store::{
            validate_agent_conversation_admission, AgentConversationMutation, SandboxStoreError,
        },
        Agent, AgentLogKind, AgentOperationDelivery, AgentOperationKind, Sandbox,
    },
};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession,
};

use crate::{
    agent_log_segments::TransactionLogError,
    transaction_terminal::GuardedTerminal as _,
    work_lease_update::{with_fence, OWN_RUNTIME_VERSIONS},
    work_publication,
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    admission_parent, asks_payer, policy_admits, prompt_waits, reads_access, writer_fences_hold,
    writer_proof, ParentSource, WriterProof,
};

type Applied<T> = Result<T, TransactionLogError>;

/// What the application reads and records for a conversation write, each time on the caller's session.
pub trait ConversationAuthority: Sync {
    /// Read the current access to this target. A refused read gives nothing.
    fn read_access(
        &self,
        target: &ResourceTarget,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<ResourceAccessSnapshot>, Error>> + Send;
    /// Write the fence of the binding that carries this conversation.
    fn fence_binding(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<()>> + Send;
    /// Ask the payer of this Sandbox from the standing that is already stored.
    fn check_credit(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<()>> + Send;
    /// Meter the Sandbox after its write.
    fn record_saved(
        &self,
        sandbox: &Sandbox,
        previous_revision: u64,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<()>> + Send;

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError>;
    /// Whether this policy gives the Sandbox to one person.
    fn is_personal(policy: &Document, sandbox: &Sandbox) -> Result<bool, SandboxStoreError>;
    fn replacement_fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError>;
}

/// Check the writer once more, immediately before the commit. A refusal ends the transaction.
// formal: core — Refuse a write whose fence has ended, and keep a prompt that its owner cannot start yet. | Layer 2 fences and task local | The member fence may be much older than this commit. A kept prompt can be repeated, a sent one cannot. Also decided by conversation_admission::rules::prompt_waits. | conversation_admission::rules::writer_fences_hold
pub async fn require_current(
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let settings = mutation.settings_fence.as_ref();
    let execution = mutation.execution_fence.as_ref();
    let trigger = mutation.trigger_execution_fence.as_ref();
    let refusal = if !writer_fences_hold(
        settings.map(|fence| fence.require_current().is_ok()),
        execution.map(|fence| fence.require_current().is_ok()),
        trigger.map(|fence| fence.require_current().is_ok()),
    ) {
        InterruptBindReject::Authorization.record();
        SandboxStoreError::Conflict
    } else if prompt_waits(
        mutation.command_claim.is_some(),
        sends_prompt(mutation),
        execution_authority().map(|owner| owner.can_start_prompt()),
    ) {
        SandboxStoreError::Unavailable("prompt dispatch requires a renewed lease".into())
    } else {
        return Ok(());
    };
    let _ = session.abort_guarded().await;
    Err(refusal)
}

// formal: blocked — Find the first event of a prompt dispatch. | Layer 2 Agent log | Decided by conversation_admission::rules::prompt_waits. | conversation_admission::only_the_dispatch_of_a_message_sends_a_prompt
pub fn sends_prompt(mutation: &AgentConversationMutation) -> bool {
    matches!(
        mutation.agent_logs.first(),
        Some(AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
            ..
        })
    )
}

// formal: blocked — Compare the kind of the running operation. | Layer 2 Agent operation | Decided by conversation_admission::rules::asks_payer. | conversation_admission::only_the_sole_delivery_of_an_interrupt_asks_no_payer
pub fn runs_interrupt(mutation: &AgentConversationMutation) -> Option<bool> {
    let operation = mutation.agent.conversation.operation.as_ref();
    operation.map(|operation| operation.intent.kind() == AgentOperationKind::Interrupt)
}

// formal: blocked — Find the sole event of an Interrupt delivery. | Layer 2 Agent log | Decided by conversation_admission::rules::asks_payer. | conversation_admission::only_the_sole_delivery_of_an_interrupt_asks_no_payer
pub fn delivers_interrupt(mutation: &AgentConversationMutation) -> bool {
    matches!(
        mutation.agent_logs.as_slice(),
        [AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::Interrupt,
            ..
        }]
    )
}

impl CoreStore {
    /// Validate the write against its Sandbox, prove its writer, ask its payer, and lock the Sandbox for the commit.
    // formal: core — Read the access of a fenced command first, then validate, prove, ask the payer and lock in this order. | MongoDB driver and Layer 2 admission | A write without a Sandbox guard is decided by Layer 2 alone. Also decided by conversation_admission::rules::admission_parent, conversation_admission::rules::writer_proof, conversation_admission::rules::asks_payer. | conversation_admission::rules::reads_access
    pub async fn admit_conversation_write<A: ConversationAuthority>(
        &self,
        authority: &A,
        current: &Agent,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> Applied<()> {
        let fence = mutation.execution_fence.as_ref();
        let access = match fence {
            Some(fence) if reads_access(true, mutation.admission_guard.is_some()) => authority
                .read_access(&fence.target(), session)
                .await
                .map_err(TransactionLogError::Driver)?,
            _ => None,
        };
        let parent = self
            .guarded_sandbox::<A>(mutation, access.as_ref(), session)
            .await?;
        validate_agent_conversation_admission(current, parent.as_ref(), mutation)
            .inspect_err(|_| InterruptBindReject::ParentFence.record())?;
        let Some(parent) = parent else {
            return Ok(());
        };
        self.prove_writer(authority, mutation, access.as_ref(), &parent, session)
            .await?;
        if asks_payer(
            mutation.command_claim.is_some(),
            runs_interrupt(mutation),
            delivers_interrupt(mutation),
        ) {
            authority.check_credit(&parent, session).await?;
        }
        self.lock_sandbox(authority, mutation, parent, session)
            .await
    }

    // formal: core — Use the Sandbox of the access that was read only when the guard names it. Every other guard reads its own. | MongoDB driver and Layer 2 access | A missing or damaged Sandbox keeps its own answer. | conversation_admission::rules::admission_parent
    async fn guarded_sandbox<A: ConversationAuthority>(
        &self,
        mutation: &AgentConversationMutation,
        access: Option<&ResourceAccessSnapshot>,
        session: &mut ClientSession,
    ) -> Applied<Option<Sandbox>> {
        let guard = mutation
            .admission_guard
            .as_ref()
            .map(|guard| &guard.sandbox_id);
        let seen = access.map(|access| &access.lineage.sandbox);
        let same = seen.map(|seen| Some(&seen.id) == guard);
        match (admission_parent(guard.is_some(), same), guard) {
            (ParentSource::Access, _) => Ok(seen.cloned()),
            (ParentSource::Stored, Some(guard)) => self
                .sandboxes()
                .find_one(doc! { "_id": guard.as_str() })
                .session(session)
                .await
                .map_err(TransactionLogError::Driver)?
                .as_ref()
                .map(A::read_sandbox)
                .transpose()
                .map_err(TransactionLogError::Domain),
            _ => Ok(None),
        }
    }

    // formal: core — Compare the one proof of this writer with what the transaction reads. | MongoDB driver and Layer 2 fences | Without a policy the owner of the Sandbox writes. Also decided by conversation_admission::rules::policy_admits. | conversation_admission::rules::writer_proof
    async fn prove_writer<A: ConversationAuthority>(
        &self,
        authority: &A,
        mutation: &AgentConversationMutation,
        access: Option<&ResourceAccessSnapshot>,
        parent: &Sandbox,
        session: &mut ClientSession,
    ) -> Applied<()> {
        let settings = mutation.settings_fence.as_ref();
        let execution = mutation.execution_fence.as_ref();
        let proof = writer_proof(
            settings.is_some(),
            execution.is_some(),
            mutation.command_claim.is_some(),
            mutation.trigger_execution_fence.is_some(),
        );
        match (proof, settings, execution) {
            (WriterProof::Checked, ..) => Ok(()),
            (WriterProof::Settings, Some(fence), _) => {
                let access = authority
                    .read_access(fence.target(), session)
                    .await
                    .map_err(TransactionLogError::Driver)?
                    .ok_or(SandboxStoreError::Conflict)?;
                fence
                    .validate_snapshot(&access)
                    .map_err(|_| SandboxStoreError::Conflict.into())
            }
            (WriterProof::Execution, _, Some(fence)) => {
                let binding = authority.fence_binding(fence.binding_authority(), session);
                binding.await.inspect_err(|error| {
                    if matches!(error, TransactionLogError::Domain(_)) {
                        InterruptBindReject::Authorization.record();
                    }
                })?;
                if access.is_some_and(|access| fence.validate_snapshot(access).is_ok()) {
                    return Ok(());
                }
                Err(unauthorized())
            }
            (WriterProof::Policy, ..) => {
                let policy = self
                    .resource_policy_rows()
                    .find_one(doc! { "_id": parent.id.as_str() })
                    .session(session)
                    .await
                    .map_err(TransactionLogError::Driver)?;
                let personal = policy
                    .map(|policy| A::is_personal(&policy, parent))
                    .transpose()?;
                if policy_admits(personal) {
                    return Ok(());
                }
                Err(unauthorized())
            }
            _ => Err(SandboxStoreError::Conflict.into()),
        }
    }

    /// Write the Sandbox row. This orders the admission against maintenance, lifecycle and policy commits, also where no policy row exists.
    // formal: core — Lock the Sandbox at the revision that was read, and meter it after its write. | MongoDB driver and Layer 2 Sandbox | An ended recovery pause is written with the lock. | worktrees::rules::cas_matched_one
    async fn lock_sandbox<A: ConversationAuthority>(
        &self,
        authority: &A,
        mutation: &AgentConversationMutation,
        mut parent: Sandbox,
        session: &mut ClientSession,
    ) -> Applied<()> {
        let revision = parent.revision;
        let resumed = parent
            .cancel_recovery_pause(&mutation.appended_at)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let fields = resumed
            .then(|| A::replacement_fields(&parent))
            .transpose()?;
        let stored = i64::try_from(revision).map_err(|_| SandboxStoreError::Conflict)?;
        let locked = with_fence(
            &self.sandboxes(),
            doc! {
                "_id": parent.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": stored,
            },
            fields,
            "agent_conversation_admission_fence",
            session,
            OWN_RUNTIME_VERSIONS,
            work_publication::for_collection,
        )
        .await
        .map_err(TransactionLogError::Driver)?;
        if !cas_matched_one(locked.matched_count) {
            InterruptBindReject::ParentFence.record();
            return Err(SandboxStoreError::Conflict.into());
        }
        authority.record_saved(&parent, revision, session).await
    }
}

// formal: no decision — Record the refused writer and answer a conflict.
fn unauthorized() -> TransactionLogError {
    InterruptBindReject::Authorization.record();
    SandboxStoreError::Conflict.into()
}
