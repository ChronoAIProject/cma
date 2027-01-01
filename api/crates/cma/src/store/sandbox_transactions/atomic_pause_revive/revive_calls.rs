//! The steps of a Revive that belong to other owners of this store.

use std::collections::BTreeSet;

use cma_core_store::sandbox_transactions::image_update_publication::{
    ImageUpdateReopenCalls, ImageUpdateReopenSnapshot,
};
use cma_core_store::sandbox_transactions::image_update_reopen::ImageUpdateReopenChanges;
use cma_core_store::sandbox_transactions::revive_publication::admission::{
    revive_fields, ReviveAdmissionCalls, ReviveCandidate,
};
use cma_core_store::sandbox_transactions::revive_publication::{
    CredentialCustody, RevivePublicationCalls, ReviveReceipt, VerifiedRevive,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AdmissionRequest};
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, Document};
use mongodb::ClientSession;

use super::super::transaction::retained_operation_fields;
use super::admission_calls::stage_operation;
use super::agents::{agent_calls, AuditedLog};
use super::{corrupt, CurrentRevivePublication, RetainedPause, RetainedPauseCause};
use crate::agent_lifecycle::valid_immutable_image;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::agent_receiver_pause::{retain_revive_predecessor, RevivePauseProof};
use crate::store::agent_stop_runtime::{capture_pause_proof_for_revive, ReviveClosureEvidence};
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_events::append_in_transaction;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::atomic_update::{
    ImageUpdatePublication, IMAGE_UPDATE_READS, UPDATE_STATUS,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::MongoSandboxCredentialStore;

type VerifiedParts = (
    SandboxLifecycleMutation,
    Vec<RetainedDirectoryTombstone>,
    Vec<(AgentId, HostedAttachmentIdentity)>,
    Option<BTreeSet<AgentId>>,
);

pub(super) fn admission_calls() -> ReviveAdmissionCalls<MongoSandboxStore, RevivePauseProof> {
    ReviveAdmissionCalls {
        read_agent,
        read_row: |store, session, current| {
            Box::pin(store.read_retained_admission(session, current, AdmissionRequest::Revive))
        },
        operation_fields: retained_operation_fields,
        pause_proof: capture_pause_proof_for_revive,
        immutable_image: valid_immutable_image,
        stage: stage_operation,
    }
}

fn publication_calls(
) -> RevivePublicationCalls<MongoSandboxStore, MongoSandboxCredentialStore, AuditedLog> {
    RevivePublicationCalls {
        agents: agent_calls(),
        keep_receiver: retain_revive_predecessor,
        carry_owner_stop: |store, scope, stop| {
            Box::pin(async move {
                let pause = bson::deserialize_from_bson(stop.pause_proof.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
                store
                    .carry_owner_stop_closure(
                        scope,
                        stop.current,
                        stop.next,
                        stop.reopened,
                        ReviveClosureEvidence {
                            pause,
                            predecessor: stop.predecessor,
                            revive: stop.revive,
                            dispatch: stop.receipt.dispatch_sha256,
                            receipt: stop.receipt.receipt_sha256,
                            home: stop.home,
                            boot: stop.boot,
                            generation: stop.generation,
                        },
                    )
                    .await
            })
        },
        credential: |credentials, session, sandbox, generation| {
            Box::pin(async move {
                let material = credentials
                    .get_in_session(&sandbox.id, generation, session)
                    .await
                    .map_err(|error| {
                        ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string()))
                    })?;
                Ok(material.map(|material| CredentialCustody {
                    source_is_valid: material.matches_source(),
                    connection_matches: material.matches_connection(sandbox),
                    sandbox_id: material.sandbox_id.clone(),
                    owner: material.owner.clone(),
                    source: material.source.clone(),
                    authority: material.authority.clone(),
                }))
            })
        },
        clear_tombstones: |store, session, sandbox, fence, tombstones| {
            Box::pin(store.clear_retained_reopen_tombstones(session, sandbox, fence, tombstones))
        },
        append_event: |store, session, sandbox, at, event| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox, at, event)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        wake: |store, sandbox, ready| {
            store.notify_revived_agents(sandbox, ready);
            store.agent_parent_ready.notify_waiters();
            store.sandbox_admitted.notify_one();
            store.notify_workspace_admitted(sandbox);
        },
    }
}

/// A reopened image update publishes its Agents and its credential like a Revive.
fn update_calls(
) -> ImageUpdateReopenCalls<MongoSandboxStore, MongoSandboxCredentialStore, AuditedLog> {
    ImageUpdateReopenCalls {
        companions: publication_calls(),
        status: UPDATE_STATUS,
        stage_pause: |store, scope, pause| {
            Box::pin(async move {
                let request = RetainedPause {
                    operation_id: pause.key,
                    owner_member: &pause.ctx.lease.owner_member,
                    owner_epoch: pause.ctx.owner_epoch,
                    at: &pause.sandbox.updated_at,
                    cause: RetainedPauseCause::Manual,
                    notice: pause.notice,
                };
                let admitted = Some(pause.admitted_at_ms);
                store
                    .stage_retained_pause_with_agents_at(scope, pause.sandbox, request, admitted)
                    .await?;
                Ok(())
            })
        },
        wake: |store| {
            if let Some(wake) = &store.agent_command_admitted {
                wake.notify_one();
            }
            store.agent_parent_ready.notify_waiters();
            store.sandbox_admitted.notify_one();
        },
    }
}

impl MongoSandboxStore {
    /// The publication is allocated before the caller polls it: boxing inside
    /// an async caller would still reserve its construction temporary there.
    pub(crate) fn publish_image_update_reopen<'a>(
        &'a self,
        ctx: &'a OperationContext,
        publication: ImageUpdatePublication<'a>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> Result<ImageUpdateReopenChanges, SandboxStoreError>
            + Send
            + 'a,
    ) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(self.reopen_updated_sandbox(ctx, publication, verify))
    }

    async fn reopen_updated_sandbox(
        &self,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> Result<ImageUpdateReopenChanges, SandboxStoreError>
            + Send,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let (reads, calls) = (&IMAGE_UPDATE_READS, update_calls());
        self.core()
            .publish_image_update_reopen(self, ctx, publication, verify, reads, &calls)
            .await
    }

    pub(in crate::store) async fn stage_retained_runtime_transition(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        next: &Sandbox,
        lease: &ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), ApplyError> {
        self.core()
            .stage_runtime_transition(
                self,
                session,
                (current, next),
                (lease, owner_epoch),
                Read::find,
                &admission_calls(),
            )
            .await
    }

    pub(crate) async fn publish_retained_revive(
        &self,
        ctx: &OperationContext,
        dispatch_sha256: &str,
        receipt_sha256: &str,
        credential: Option<(&MongoSandboxCredentialStore, &SandboxCredentialAuthority)>,
        verify: impl FnOnce(CurrentRevivePublication) -> Result<VerifiedParts, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let receipt = ReviveReceipt {
            dispatch_sha256,
            receipt_sha256,
        };
        let verify = |current| {
            let (mutation, tombstones, attachments, reopened) = verify(current)?;
            Ok(VerifiedRevive {
                mutation,
                tombstones,
                attachments,
                reopened,
            })
        };
        self.core()
            .publish_retained_revive(self, ctx, receipt, credential, verify, &publication_calls())
            .await
    }
}

/// The complete fields of an admitted Revive, shared with runtime loss.
pub(in crate::store) fn retained_revive_fields(
    row: &Document,
    source: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
    owner_epoch: u64,
) -> Result<Document, ApplyError> {
    let revive = ReviveCandidate {
        current: source,
        row,
        next,
        lease,
        owner_epoch,
    };
    revive_fields(revive, &admission_calls())
}
