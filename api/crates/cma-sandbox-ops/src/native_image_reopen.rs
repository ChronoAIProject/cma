//! Qualify, send and publish the exact retained image reopen.

use std::{
    collections::BTreeMap,
    future::Future,
    time::{Duration, UNIX_EPOCH},
};

use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceProof, RollbackCause,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{SandboxLifecycleAgentMutation, SandboxStoreError},
    Agent, RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxStatus, Worktree,
};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, CredentialPlan, ReopenAgent, RetainedDirectoryTombstone, RuntimeIdentity,
};
use layer3_adapter::{
    AdapterError, AgentOpenRequest, ConversationId, RuntimeCredential, RuntimeHandle, RuntimeStatus,
};
use sha2::{Digest, Sha256};

use crate::{
    credential_material::{CredentialCustodyError, CredentialMaterial},
    runtime_mapping::runtime_options,
    worker::lifecycle::{
        conversations::{DispatchedRetainedReopen, RetainedReopenDispatch},
        image_update_refusal::{
            image_update_phase_refusal, image_update_provider_error, image_update_store_error,
        },
        image_update_reopen::{
            image_reopen_authority, image_reopen_conversation, image_reopen_custody_material,
            image_reopen_deadline, image_reopen_live_custody,
            image_reopen_publication_claim_matches, image_reopen_publication_millis,
            image_reopen_target_succeeded,
        },
        reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedReopenBatch},
        reopen_publication::retained_reopen_agent_mutations,
    },
};

type ReopenError = PhaseBError<Duration, tokio::time::Instant>;

pub struct ImageUpdateReceipt<Dispatch> {
    context: OperationContext,
    dispatch: Dispatch,
    batch: DispatchedRetainedReopen,
    credential: SandboxCredentialAuthority,
    image: String,
    attempt: ReopenAttempt,
}

impl<Dispatch> ImageUpdateReceipt<Dispatch> {
    // formal: no decision — Borrow the exact bound operation used to send this receipt.
    pub fn context(&self) -> &OperationContext {
        &self.context
    }

    // formal: no decision — Read the admitted generation's original reopen attempt.
    pub fn attempt(&self) -> ReopenAttempt {
        self.attempt
    }
}

pub type ImageReopenParticipants = (
    ActiveOpLease,
    Vec<(Agent, Worktree)>,
    Vec<RetainedDirectoryTombstone>,
);

pub struct ImageReopenReads<Material, Participants, Clock, Live> {
    pub material: Material,
    pub participants: Participants,
    pub clock: Clock,
    pub live: Live,
}

pub struct ImageReopenBoot<'a> {
    pub sandbox: &'a Sandbox,
    pub context: &'a OperationContext,
    pub runtime: &'a RuntimeHandle,
    pub observed: RuntimeStatus,
    pub attempt: ReopenAttempt,
}

// formal: blocked — Read material and fresh custody in order, record the exact batch and send only on a confirmed write. | credential, Store and provider futures and wire codecs | image_reopen_authority, image_reopen_deadline, image_reopen_custody_material, image_reopen_live_custody, RetainedReopenBatch::new, Confirmed::confirms_retry | native_image_reopen::reopen_records_the_exact_batch_before_sending
pub async fn reopen_image_update<
    Material,
    ReadMaterial,
    Participants,
    Clock,
    Live,
    Dispatch,
    Send,
>(
    boot: ImageReopenBoot<'_>,
    image: String,
    reads: ImageReopenReads<Material, Participants, Clock, Live>,
    make_dispatch: impl FnOnce(
        &RetainedReopenDispatch,
        &RuntimeIdentity,
        &[RetainedDirectoryTombstone],
    ) -> Dispatch,
    record: impl AsyncFnOnce(&Dispatch) -> Result<Confirmed<()>, SandboxStoreError>,
    send: impl FnOnce(RetainedReopenBatch, RuntimeIdentity, RetainedReopenDispatch) -> Send,
) -> Result<ImageUpdateReceipt<Dispatch>, ReopenError>
where
    Material: FnOnce(u64) -> ReadMaterial,
    ReadMaterial: Future<Output = Result<Option<CredentialMaterial>, CredentialCustodyError>>,
    Participants: Future<Output = Result<Option<ImageReopenParticipants>, SandboxStoreError>>,
    Clock: Future<Output = Result<i64, SandboxStoreError>>,
    Live: Future<Output = Result<Option<ActiveOpLease>, SandboxStoreError>>,
    Send: Future<
        Output = Result<
            Option<layer3_adapter::Result<DispatchedRetainedReopen>>,
            SandboxStoreError,
        >,
    >,
{
    let ImageReopenBoot {
        sandbox,
        context: ctx,
        runtime,
        observed: status,
        attempt,
    } = boot;
    let ImageReopenReads {
        material,
        participants,
        clock,
        live,
    } = reads;
    let authority = image_reopen_authority(
        sandbox.credential.current.as_ref(),
        sandbox.credential.pending.is_some(),
    )
    .ok_or(PhaseBError::Fatal)?;
    // Managed material must cover the whole leg, including a delayed replay.
    let managed = sandbox.credential.source.is_managed();
    let expires = if managed {
        layer2_core::seconds_from_rfc3339(&authority.expires_at)
    } else {
        None
    };
    image_reopen_deadline(attempt, ctx.lease.deadline_at_ms, managed, expires)
        .ok_or(PhaseBError::Fatal)?;
    let observed = material(authority.generation).await;
    let material = image_reopen_custody_material(observed).map_err(image_update_phase_refusal)?;
    if !material.qualifies_image_reopen(sandbox, authority) {
        return Err(PhaseBError::Fatal);
    }
    let (earlier, slots, tombstones) = participants
        .await
        .map_err(image_update_store_error)?
        .ok_or(PhaseBError::CustodyLost)?;
    // `ctx` keeps the expiry admitted before the boot, and `earlier`
    // keeps the one in the snapshot the participants were collected
    // from. Renewal can extend custody after either. Sample the clock
    // first, then re-read the live custody behind the server's `$$NOW`
    // guard: custody found live after the sample was live at it. Only a
    // lease that really expired loses custody.
    let now_ms = clock.await.map_err(image_update_store_error)?;
    let observed_lease = live.await.map_err(image_update_store_error)?;
    let lease = image_reopen_live_custody(&earlier, observed_lease, now_ms)
        .ok_or(PhaseBError::CustodyLost)?;
    let key = ctx
        .keys()
        .supervisor_operation_key("update.reopen_launch_plan");
    let slots = slots
        .iter()
        .map(|(agent, worktree)| {
            let options = runtime_options(agent, sandbox, worktree);
            let conversation =
                image_reopen_conversation(agent.conversation.conversation_id.as_deref())
                    .map_err(image_update_phase_refusal)?;
            let open = AgentOpenRequest::new(key.as_str(), options, Some(conversation.to_owned()));
            let launch = layer3_adapter::codex::render_launch(&open)
                .map_err(|error| image_update_provider_error(&error))?;
            Ok((
                agent,
                ReopenAgent {
                    agent_id: open.options.slot,
                    conversation_id: ConversationId::new(conversation),
                    cwd: open.options.working_directory,
                    home: open.options.home_directory,
                    launch: AgentProcessPlan {
                        program: launch.program,
                        args: launch.args,
                        env: launch.env,
                    },
                },
            ))
        })
        .collect::<Result<Vec<_>, ReopenError>>()?;
    let receiver = RuntimeIdentity {
        sandbox_id: status.sandbox_id,
        generation: status.generation,
        home_identity: status.home_identity,
        boot_id: status.boot_id,
    };
    let batch = RetainedReopenBatch::new(
        ReopenAuthority {
            lease: &lease,
            originating_fence: lease.originating_fence(),
            owner_epoch: ctx.owner_epoch,
            runtime: receiver.clone(),
            attempt,
            now_ms,
        },
        CredentialPlan {
            value: RuntimeCredential::new(material.value.expose()),
            custody_generation: Some(authority.generation),
            github_route: material.github_route,
        },
        tombstones,
        slots,
    )
    .map_err(|error| image_update_provider_error(&error))?;
    let batch_identity = batch
        .dispatch_identity(runtime)
        .map_err(|error| image_update_provider_error(&error))?;
    let dispatch = make_dispatch(
        &batch_identity,
        &receiver,
        &batch.request().request.pending_dir_tombstones,
    );
    let confirmation = record(&dispatch).await.map_err(image_update_store_error)?;
    if !confirmation.confirms_retry() {
        return Err(PhaseBError::CustodyLost);
    }
    let batch = send(batch, receiver, batch_identity)
        .await
        .map_err(image_update_store_error)?
        .ok_or(PhaseBError::CustodyLost)?
        .map_err(|error| image_update_provider_error(&error))?;
    Ok(ImageUpdateReceipt {
        context: ctx.clone(),
        dispatch,
        batch,
        credential: authority.clone(),
        image,
        attempt,
    })
}

pub struct ImageReopenWrite<'a, Dispatch> {
    pub context: &'a OperationContext,
    pub dispatch: &'a Dispatch,
    pub receipt_sha256: &'a str,
    pub credential: &'a SandboxCredentialAuthority,
    pub rollback: Option<(QuiescenceProof, RollbackCause)>,
}

pub type ImageReopenChanges = (
    Sandbox,
    Vec<SandboxLifecycleAgentMutation>,
    BTreeMap<AgentId, HostedAttachmentIdentity>,
    Vec<RetainedDirectoryTombstone>,
);

pub struct ImageReopenVerification<'a> {
    batch: DispatchedRetainedReopen,
    attempt: ReopenAttempt,
    receiver: &'a RuntimeIdentity,
    runtime_id: &'a str,
    owner_epoch: u64,
    now_ms: i64,
    at: &'a str,
    image: &'a str,
    target_succeeded: bool,
}

impl ImageReopenVerification<'_> {
    // formal: blocked — Qualify the original receipt in the borrowed transaction snapshot and prepare its exact mutations. | verified receipt and Sandbox aggregate | verify_publication, retained_reopen_agent_mutations | native_image_reopen::image_publication_keeps_the_original_parent_and_receipt
    pub fn verify(
        self,
        sandbox: Sandbox,
        current_agents: Vec<Agent>,
    ) -> Result<ImageReopenChanges, SandboxStoreError> {
        let Self {
            batch,
            attempt,
            receiver,
            runtime_id,
            owner_epoch,
            now_ms,
            at,
            image,
            target_succeeded,
        } = self;
        let lease = sandbox
            .operation_lease()
            .ok_or(SandboxStoreError::Conflict)?;
        let reopen = ReopenAuthority {
            lease,
            originating_fence: lease.originating_fence(),
            owner_epoch,
            runtime: receiver.clone(),
            attempt,
            now_ms,
        };
        let handle = RuntimeHandle::new(runtime_id);
        let verified = batch
            .verify_publication(&reopen, &handle, &current_agents)
            .map_err(|error| match error {
                AdapterError::Rejected(_) => SandboxStoreError::Conflict,
                other => SandboxStoreError::Corrupt(other.to_string()),
            })?;
        let generation = receiver.generation;
        let agents = retained_reopen_agent_mutations(&verified, &current_agents, generation, at)?;
        let attachments = agents
            .iter()
            .filter_map(|change| {
                let id = &change.agent.id;
                verified
                    .attachment_identity(id)
                    .map(|identity| (id.clone(), identity))
            })
            .collect();
        let mut next = sandbox;
        next.require_unpublished_runtime_quiescence()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.lifecycle.unpublished_recovery = None;
        next.lifecycle.unpublished_recovery_attempted = false;
        next.runtime = Some(RuntimeBinding {
            runtime_id: handle.0,
            boot_id: Some(receiver.boot_id.clone()),
            runtime_version: image.to_owned(),
            provision_generation: Some(generation),
            bound_at: at.to_owned(),
        });
        next.lifecycle.suspended_runtime = None;
        next.lifecycle.runtime_generation_high_water = generation;
        if target_succeeded {
            next.complete_runtime_update_publication(at)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        }
        next.lifecycle.home_recovery = None;
        next.lifecycle.rollback_image = None;
        next.lifecycle.paused_notice = None;
        next.transition(SandboxStatus::Active, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok((
            next,
            agents,
            attachments,
            verified.acknowledged_tombstones().to_vec(),
        ))
    }
}

// formal: blocked — Check the complete original claim before encoding and sampling time, then publish through the caller's fenced Store. | Serde, SHA-256, SystemTime and Store future | image_reopen_publication_claim_matches, image_reopen_publication_millis, image_reopen_target_succeeded, Confirmed::confirms_retry | native_image_reopen::image_publication_keeps_the_original_parent_and_receipt
pub async fn publish_image_reopen<Store, Dispatch>(
    expected: &OperationContext,
    receipt: ImageUpdateReceipt<Dispatch>,
    rollback: Option<(QuiescenceProof, RollbackCause)>,
    store: &Store,
    clock: impl Future<Output = Result<i64, SandboxStoreError>>,
    dispatch_view: fn(&Dispatch) -> (&str, &RuntimeIdentity),
    publish: for<'a> fn(
        &'a Store,
        ImageReopenWrite<'a, Dispatch>,
        ImageReopenVerification<'a>,
    ) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>>,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let ImageUpdateReceipt {
        context,
        dispatch,
        batch,
        credential,
        image,
        attempt,
    } = receipt;
    if !image_reopen_publication_claim_matches(expected.receiver_claim(), context.receiver_claim())
    {
        return Ok(Confirmed::Superseded);
    }
    let receipt_bytes = serde_json::to_vec(batch.receipt())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let receipt_sha256 = format!("{:x}", Sha256::digest(receipt_bytes));
    let now_ms = clock.await?;
    let now = image_reopen_publication_millis(now_ms)
        .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
        .ok_or_else(|| {
            SandboxStoreError::Corrupt("invalid image update publication time".into())
        })?;
    let at = layer2_core::rfc3339_at(now);
    let target_succeeded = image_reopen_target_succeeded(&rollback);
    let (runtime_id, receiver) = dispatch_view(&dispatch);
    let result = publish(
        store,
        ImageReopenWrite {
            context: &context,
            dispatch: &dispatch,
            receipt_sha256: &receipt_sha256,
            credential: &credential,
            rollback,
        },
        ImageReopenVerification {
            batch,
            attempt,
            receiver,
            runtime_id,
            owner_epoch: context.owner_epoch,
            now_ms,
            at: &at,
            image: &image,
            target_succeeded,
        },
    )
    .await?;
    if result.confirms_retry() {
        tracing::info!(
            sandbox_id = %context.sandbox_id, operation_id = %context.lease.op_id,
            generation = receiver.generation, boot_id = %receiver.boot_id,
            home_identity = %receiver.home_identity, %image, %receipt_sha256,
            "Image update reopen publication confirmed"
        );
    }
    Ok(result)
}
