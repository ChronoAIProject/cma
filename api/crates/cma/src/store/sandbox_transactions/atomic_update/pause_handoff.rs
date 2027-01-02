use super::publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
use super::{conflict, corrupt, signed, ApplyError, MongoSandboxStore};
use crate::sandbox::native_image_update::{credential_authority_view, credential_source_view};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_controls::atomic_pause_revive::RetainedAgentPublication;
use crate::store::MongoSandboxCredentialStore;
use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_credential_source_matches, image_optional_credential_authority_matches,
    image_reopen_material, ImageReopenMaterialRead, ImageReopenMaterialStep,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_attachment, image_credential_ledger, image_publication_material, image_replay_guard,
    image_replay_leg, image_replay_proof, ImageAttachmentAgent, ImageAttachmentProof,
    ImageAttachmentTarget, ImageCredentialIdentity, ImageCredentialLedger, ImageCredentialRead,
    ImageCredentialStep, ImagePublicationCredential, ImageReplayField, ImageReplayGuard,
    ImageServiceGrant, ImageServiceScope,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxRecoveryPause,
    SandboxSignInState,
};
use layer2_core::{AgentId, ServiceId};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;
use std::collections::BTreeMap;

// formal: no decision — Derive the fixed recovery Pause action from the original keys.
pub(super) fn recovery_pause_key(ctx: &OperationContext) -> String {
    ctx.keys()
        .supervisor_operation_key("update.recovery_resume_pause")
        .to_string()
}

// formal: no decision — Encode the checked successor from cma_operation_runner::writer::next_revision, the original key and the exact notice.
pub(super) fn recovery_pause_identity(
    ctx: &OperationContext,
    pause: &SandboxRecoveryPause,
) -> Result<Document, ApplyError> {
    Ok(doc! {
        "operation_id": recovery_pause_key(ctx),
        "origin_fence": signed(cma_operation_runner::writer::next_revision(ctx.lease.op_fence).ok_or_else(conflict)?, "successor Pause fence").map_err(super::corrupt)?,
        "notice": &pause.notice,
    })
}

/// Qualify the exact Op 8 receipt and its deterministic Pause successor.
/// The Pause lease may already have renewed or been taken over.
// formal: no decision — Encode the exact replay fields selected by cma_operation_runner::writer::next_revision and cma_operation_runner::fenced_timeout::image_update_rules::{image_replay_leg, image_replay_proof, image_replay_guard}.
pub(super) fn recovery_pause_replay(
    ctx: &OperationContext,
    publication: &ImageUpdatePublication<'_>,
    expected_pause: Option<&SandboxRecoveryPause>,
) -> Result<Document, ApplyError> {
    let number =
        |value| signed(value, "recovery Pause fence or generation").map_err(super::corrupt);
    let fence = number(ctx.lease.op_fence)?;
    let next = number(
        cma_operation_runner::writer::next_revision(ctx.lease.op_fence).ok_or_else(conflict)?,
    )?;
    let dispatch = publication.dispatch;
    let mut filter = doc! {
        "_id": ctx.resource_id(),
        "op_image_update_result.operation_id": &ctx.lease.op_id,
        "op_image_update_result.origin_fence": number(ctx.lease.originating_fence())?,
        "op_image_update_result.write_fence": fence,
        "op_image_update_result.owner_epoch": number(ctx.owner_epoch)?,
        "op_image_update_result.target_deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_image_update_result.generation": number(dispatch.receiver.generation)?,
        "op_image_update_result.runtime_id": &dispatch.runtime_id,
        "op_image_update_result.boot_id": &dispatch.receiver.boot_id,
        "op_image_update_result.dispatch_sha256": &dispatch.payload_sha256,
        "op_image_update_result.receipt_sha256": publication.receipt_sha256,
        "op_image_update_result.rollback": publication.rollback.is_some(),
        "op_image_update_result.recovery_pause.operation_id": recovery_pause_key(ctx),
        "op_image_update_result.recovery_pause.origin_fence": next,
        "op_lease.op_kind": "pause_sandbox",
        "op_lease.op_id": recovery_pause_key(ctx),
    };
    let field = image_replay_leg(publication.rollback.is_some()).dispatch;
    filter.insert(
        field,
        mongodb::bson::serialize_to_bson(dispatch).map_err(|error| corrupt(error.to_string()))?,
    );
    let evidence = publication
        .rollback
        .as_ref()
        .map(|(proof, cause)| ((proof, cause), proof.matches(ctx)));
    if let Some((proof, cause)) = image_replay_proof(evidence).map_err(|()| conflict())? {
        filter.insert(
            "op_image_update_result.recovery_rollback_cause",
            mongodb::bson::serialize_to_bson(cause).map_err(|error| corrupt(error.to_string()))?,
        );
        filter.insert(
            "op_image_update_result.recovery_rollback_proof",
            mongodb::bson::serialize_to_bson(proof.observation())
                .map_err(|error| corrupt(error.to_string()))?,
        );
    }
    let mut exact = Vec::new();
    for (field, value) in &filter {
        let path = format!("${field}");
        if matches!(
            image_replay_guard::<()>(ImageReplayField::Value(value.as_i64())),
            ImageReplayGuard::IntegerAndValue
        ) {
            exact.push(doc! { "$in": [{"$type": &path}, ["int", "long"]] });
        }
        exact.push(doc! { "$eq": [path, {"$literal": value.clone()}] });
    }
    exact.extend([
        doc! { "$eq": [{"$type": "$op_lease"}, "object"] },
        doc! { "$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]] },
        doc! { "$gte": ["$op_lease.op_fence", next] },
        doc! { "$in": [{"$type": "$op_lease.admitted_fence"}, ["missing", "null", "int", "long"]] },
        doc! { "$eq": [{"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}, next] },
        doc! { "$in": ["$status", ["pausing", "paused", "active"]] },
        doc! { "$eq": [{"$type": "$op_image_update_result.recovery_pause"}, "object"] },
        doc! { "$in": [{"$type": "$op_image_update_result.recovery_pause.notice"}, ["string", "null"]] },
    ]);
    if let ImageReplayGuard::ExactPause(pause) =
        image_replay_guard(ImageReplayField::Pause(expected_pause))
    {
        exact.push(doc! { "$eq": ["$op_image_update_result.recovery_pause", {"$literal": recovery_pause_identity(ctx, pause)?}] });
    }
    filter.insert("$expr", doc! { "$and": exact });
    Ok(filter)
}

/// Keep the original order of the service lists while the credential
/// comparison borrows their text. The stored records remain the authority.
struct CredentialLists<'a> {
    reaches: Vec<&'a str>,
    grants: Vec<Vec<&'a str>>,
    scope: Option<(Vec<&'a str>, Vec<&'a str>)>,
    debt: Vec<(&'a str, &'a str)>,
}

impl<'a> CredentialLists<'a> {
    // formal: no decision — Borrow all names and debt records in the order retained by the Sandbox.
    fn borrow(state: &'a SandboxCredentialState) -> Self {
        let services =
            |list: &'a [ServiceId]| list.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        Self {
            reaches: services(&state.reaches),
            grants: state
                .service_grants
                .iter()
                .map(|grant| services(&grant.services))
                .collect(),
            scope: state
                .service_scope
                .as_ref()
                .map(|scope| (services(&scope.services), services(&scope.runtime_services))),
            debt: state
                .revoke_debt
                .iter()
                .map(|debt| (debt.provider_key_id.as_str(), debt.queued_at.as_str()))
                .collect(),
        }
    }

    // formal: no decision — Pair the original grants with the corresponding service lists from the same state.
    fn grants(&self, state: &'a SandboxCredentialState) -> Vec<ImageServiceGrant<'_>> {
        state
            .service_grants
            .iter()
            .zip(&self.grants)
            .map(|(grant, services)| ImageServiceGrant {
                services,
                authorized_by: grant.authorized_by.as_str(),
                authorized_at: &grant.authorized_at,
                floor: grant.credential_generation_floor,
            })
            .collect()
    }

    // formal: no decision — Borrow the exact recorded metadata without validating or rewriting its fields.
    fn ledger<'b>(
        &'b self,
        state: &'b SandboxCredentialState,
        grants: &'b [ImageServiceGrant<'b>],
    ) -> ImageCredentialLedger<'b> {
        let scope = state.service_scope.as_ref().zip(self.scope.as_ref()).map(
            |(scope, (services, runtime_services))| ImageServiceScope {
                revision: scope.revision,
                services,
                connection: scope.connection.as_ref().map(|selection| {
                    (selection.service.as_str(), selection.connection_id.as_str())
                }),
                authorized_by: scope.authorized_by.as_str(),
                authorized_at: &scope.authorized_at,
                floor: scope.credential_generation_floor,
                runtime: &scope.runtime,
                runtime_services,
            },
        );
        ImageCredentialLedger {
            reaches: &self.reaches,
            grants,
            scope,
            key_generation: state.key_generation,
            delivered: state.delivered,
            revoke_debt: &self.debt,
            sign_in: match state.sign_in {
                SandboxSignInState::NotRequired => 0,
                SandboxSignInState::Required => 1,
                SandboxSignInState::Complete => 2,
            },
        }
    }
}

// formal: no decision — Compare the exact original source and optional authorities via cma_operation_runner::fenced_timeout::image_provider_rules::{image_credential_source_matches, image_optional_credential_authority_matches} and pass all ordered metadata to cma_operation_runner::fenced_timeout::image_update_rules::image_credential_ledger.
fn credential_preserved(before: &SandboxCredentialState, after: &SandboxCredentialState) -> bool {
    let original = CredentialLists::borrow(before);
    let proposed = CredentialLists::borrow(after);
    let old_grants = original.grants(before);
    let new_grants = proposed.grants(after);
    image_credential_ledger(
        original.ledger(before, &old_grants),
        proposed.ledger(after, &new_grants),
        ImageCredentialIdentity {
            source: image_credential_source_matches(
                credential_source_view(&before.source),
                credential_source_view(&after.source),
            ),
            current: image_optional_credential_authority_matches(
                before.current.as_ref().map(credential_authority_view),
                after.current.as_ref().map(credential_authority_view),
            ),
            pending: image_optional_credential_authority_matches(
                before.pending.as_ref().map(credential_authority_view),
                after.pending.as_ref().map(credential_authority_view),
            ),
        },
    )
}

type LegacyAgentChange<'a> = (
    &'a Document,
    &'a Agent,
    &'a SandboxLifecycleAgentMutation,
    Option<&'a Document>,
);

pub(in crate::store) struct ImageUpdateReopenCompanions<'a> {
    pub(super) ctx: &'a OperationContext,
    pub(super) before: &'a Sandbox,
    pub(super) after: &'a Sandbox,
    pub(super) authority: &'a SandboxCredentialAuthority,
    pub(super) custody: &'a MongoSandboxCredentialStore,
    pub(super) rollback: bool,
    pub(super) legacy: Vec<LegacyAgentChange<'a>>,
    pub(super) tombstones: &'a [RetainedDirectoryTombstone],
}

impl ImageUpdateReopenCompanions<'_> {
    // formal: blocked — Verify the transaction's current credential before recording retained reopen companions. | MongoDB and credential material validation | Check image_reopen_material, credential_preserved and image_optional_credential_authority_matches before routing source and connection through image_publication_material. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::managed_desktop_update_reopens_original_conversation_on_same_pvc_after_lost_ack
    pub(in crate::store) async fn record(
        self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let material = self
            .custody
            .get_in_session(&self.before.id, self.authority.generation, session)
            .await
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
            .ok_or_else(conflict)?;
        let identity = image_reopen_material(ImageReopenMaterialRead::Identity {
            sandbox: (material.sandbox_id.as_str(), self.before.id.as_str()),
            owner: (material.owner.as_str(), self.before.owner.as_str()),
            source: (
                credential_source_view(&material.source),
                credential_source_view(&self.before.credential.source),
            ),
            authority: (
                credential_authority_view(&material.authority),
                credential_authority_view(self.authority),
            ),
        });
        let credential = ImagePublicationCredential {
            identity_matches: matches!(identity, ImageReopenMaterialStep::CheckSource),
            unchanged: credential_preserved(&self.before.credential, &self.after.credential),
            current: image_optional_credential_authority_matches(
                self.before
                    .credential
                    .current
                    .as_ref()
                    .map(credential_authority_view),
                Some(credential_authority_view(self.authority)),
            ),
            pending: self.before.credential.pending.is_some(),
        };
        if !matches!(
            image_publication_material(credential, ImageCredentialRead::Pending),
            ImageCredentialStep::CheckSource
        ) || !matches!(
            image_publication_material(
                credential,
                ImageCredentialRead::Source(material.matches_source())
            ),
            ImageCredentialStep::CheckConnection
        ) || !matches!(
            image_publication_material(
                credential,
                ImageCredentialRead::Connection(material.matches_connection(self.before)),
            ),
            ImageCredentialStep::Publish
        ) {
            return Err(conflict());
        }
        let operation_id = &self.ctx.lease.op_id;
        for (row, agent, change, attachment) in self.legacy {
            let kind = if self.rollback {
                RetainedAgentPublication::UpdateRollback(attachment, operation_id)
            } else {
                RetainedAgentPublication::UpdateTarget(attachment, operation_id)
            };
            publish_legacy_agent(
                store,
                session,
                row,
                agent,
                change,
                &self.after.updated_at,
                kind,
            )
            .await?;
        }
        store
            .clear_retained_reopen_tombstones(
                session,
                self.after,
                self.ctx.lease.op_fence,
                self.tombstones,
            )
            .await?;
        store
            .append_image_update_status(
                session,
                self.before,
                self.after,
                operation_id,
                self.rollback,
            )
            .await
    }
}

/// Allocate one legacy Agent publication before the companion record polls
/// it, so that frame does not reserve the publication's construction
/// temporary. Other legacy publication callers keep their direct await.
fn publish_legacy_agent<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    row: &'a Document,
    agent: &'a Agent,
    change: &'a SandboxLifecycleAgentMutation,
    at: &'a str,
    publication: RetainedAgentPublication<'a>,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(store.publish_legacy_retained_agent(session, row, agent, change, at, publication))
}

// formal: blocked — Build each reopened conversation attachment from the matching child and receipt. | BSON and cross-crate projection | Use revive_roster_index on the proposed and original ordered IDs. Pass the actual Agent lease, conversations and receipt to image_attachment before reading the stream. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack
pub(super) fn attachment_fields(
    ctx: &OperationContext,
    rows: &[Document],
    current: &[Agent],
    changes: &ImageUpdateReopenChanges,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let binding = changes.next.runtime.as_ref().ok_or_else(conflict)?;
    let generation = binding.provision_generation.ok_or_else(conflict)?;
    let generation_bson = super::signed(generation, "attachment generation").map_err(corrupt)?;
    use cma_operation_runner::fenced_timeout::revive_rules::revive_roster_index;
    let changed_ids = changes.agents.iter().map(|change| change.agent.id.as_str()).collect::<Vec<_>>();
    let paused_ids = current.iter().take(rows.len()).map(|agent| agent.id.as_str()).collect::<Vec<_>>();
    changes.attachments.iter().map(|(id, proof)| {
        let changed = revive_roster_index(&changed_ids, id.as_str()).ok_or_else(conflict)?;
        let agent = &changes.agents[changed].agent;
        let index = revive_roster_index(&paused_ids, id.as_str()).ok_or_else(conflict)?;
        let (row, previous) = (&rows[index], &current[index]);
        let child_lease = previous.operation_lease().ok_or_else(conflict)?;
        let conversation_generation = image_attachment(
            ImageAttachmentTarget {
                owner: changes.next.owner.as_str(),
                sandbox: changes.next.id.as_str(),
                operation: &ctx.lease.op_id,
                fence: ctx.lease.op_fence,
                slot: id.as_str(),
                runtime: &binding.runtime_id,
                boot: binding.boot_id.as_deref(),
                generation,
            },
            ImageAttachmentAgent {
                kind: child_lease.op_kind,
                operation: &child_lease.op_id,
                previous: previous.conversation.runtime_generation,
                owner: agent.owner.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                status: agent.status,
                conversation: agent.conversation.conversation_id.as_deref(),
                generation: agent.conversation.runtime_generation,
            },
            ImageAttachmentProof {
                slot: proof.slot.as_str(),
                runtime: &proof.runtime.0,
                boot: &proof.boot_id,
                fence: proof.authority_fence,
                operation: &proof.rt_op_id,
                conversation: proof.conversation_id.0.as_ref(),
            },
        ).ok_or_else(conflict)?;
        let conversation_generation_bson =
            super::signed(conversation_generation, "attachment conversation generation")
                .map_err(corrupt)?;
        let stream_id = crate::store::agent_conversation_store::checkpoint::reopened_stream(
            row, previous, agent, conversation_generation,
        )
        .map_err(ApplyError::Domain)?;
        Ok((id.clone(), doc! {
            "version": 1_i64,
            "runtime_id": &proof.runtime.0,
            "provision_generation": generation_bson,
            "boot_id": &proof.boot_id,
            "rt_op_id": &proof.rt_op_id,
            "authority_fence": super::signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": conversation_generation_bson,
            "stream_id": stream_id,
        }))
    }).collect()
}

#[cfg(test)]
#[test]
fn publication_credential_view_matches_the_complete_original_state() {
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxCredentialSource, SandboxRevokeDebt, SandboxServiceGrant,
        SandboxServiceScopeRevision, ServiceConnectionSelection,
    };
    use layer2_core::SubjectId;

    let current = SandboxCredentialAuthority {
        generation: 9,
        provider_key_id: "key".into(),
        provider_state_version: 2,
        issued_at: "issued".into(),
        expires_at: "expiry".into(),
        grant_fingerprint: "grant".into(),
    };
    let services = vec![ServiceId::new("git"), ServiceId::new("other")];
    let owner = SubjectId::new("owner");
    let original = SandboxCredentialState {
        source: SandboxCredentialSource::Managed,
        reaches: services.clone(),
        service_grants: vec![SandboxServiceGrant {
            services: services.clone(),
            authorized_by: owner.clone(),
            authorized_at: "grant".into(),
            credential_generation_floor: 4,
        }],
        service_scope: Some(SandboxServiceScopeRevision {
            revision: 6,
            services: services.clone(),
            connection: Some(ServiceConnectionSelection {
                service: services[0].clone(),
                connection_id: "connection".into(),
            }),
            authorized_by: owner,
            authorized_at: "scope".into(),
            credential_generation_floor: 7,
            runtime: RuntimeBinding {
                runtime_id: "runtime".into(),
                runtime_version: "image".into(),
                provision_generation: Some(8),
                boot_id: Some("boot".into()),
                bound_at: "bound".into(),
            },
            runtime_services: services,
        }),
        key_generation: 9,
        delivered: true,
        current: Some(current.clone()),
        pending: None,
        revoke_debt: vec![SandboxRevokeDebt {
            provider_key_id: "old".into(),
            queued_at: "queued".into(),
        }],
        sign_in: SandboxSignInState::Complete,
    };
    let mut candidates = vec![original.clone()];
    for change in 0..12 {
        let mut next = original.clone();
        match change {
            0 => next.current.as_mut().unwrap().provider_key_id = "different".into(),
            1 => next.current = None,
            2 => next.pending = Some(current.clone()),
            3 => next.reaches.reverse(),
            4 => next.service_grants[0].services.reverse(),
            5 => next.service_scope.as_mut().unwrap().runtime_services.reverse(),
            6 => next.service_scope.as_mut().unwrap().connection = None,
            7 => next.service_scope.as_mut().unwrap().runtime.bound_at = "other".into(),
            8 => next.revoke_debt[0].queued_at = "later".into(),
            9 => next.sign_in = SandboxSignInState::Required,
            10 => next.delivered = false,
            _ => next.key_generation += 1,
        }
        candidates.push(next);
    }
    for before in &candidates {
        for after in &candidates {
            assert_eq!(credential_preserved(before, after), before == after);
        }
    }
}
