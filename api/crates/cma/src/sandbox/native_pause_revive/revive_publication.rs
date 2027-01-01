//! Publish a verified same-image Revive batch, then continue the image update
//! that Op 7 retained for its Active row.

use cma_operation_runner::fenced_timeout::revive_rules::revive_publication_credential_matches;
use layer2_core::sandbox::store::SandboxStoreError;

use super::super::reopen_owned::{ReopenAttempt, ReopenAuthority};
use super::{RetainedReviveBatch, VerifiedReviveBatch};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

impl RetainedReviveBatch {
    // formal: core — Supply the original confirmed write and post-write continuation. | fenced_timeout::revive::publish_revive_reopen
    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        now_ms: i64,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::revive::publish_revive_reopen;

        let mut bound = ctx.clone();
        bound.owner_epoch = self.owner_epoch;
        publish_revive_reopen(
            self.commit_publication(store, &bound, now_ms, at),
            async || continue_image_update(store, &bound).await,
        )
        .await
    }

    // formal: core — Check the stored renewal against the dispatched credential before publication. | fenced_timeout::revive_rules::revive_publication_credential_matches
    async fn commit_publication(
        self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        now_ms: i64,
        at: &str,
    ) -> Result<(Confirmed<()>, Option<bool>), SandboxStoreError> {
        use sha2::{Digest, Sha256};

        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let result = format!("{:x}", Sha256::digest(encoded));
        // A replayed publication does not rebuild the mutation, so it checks
        // the committed row for a retained follow-up instead.
        let mut followup = None;
        let published = store
            .publish_retained_revive(
                ctx,
                &self.payload_sha256,
                &result,
                self.credential_custody
                    .as_ref()
                    .map(|(custody, authority)| (custody.as_ref(), authority)),
                |current| {
                    if !revive_publication_credential_matches(
                        &current.sandbox.credential,
                        &self.credential,
                        current.credential_renewal,
                        self.renewed_credential.as_ref().map(|authority| authority.generation),
                        |stored, prepared| stored == prepared,
                    ) {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let authority = ReopenAuthority {
                        lease: &current.lease,
                        originating_fence: ctx.lease.originating_fence(),
                        owner_epoch: ctx.owner_epoch,
                        runtime: current.receiver,
                        attempt: ReopenAttempt::Revive,
                        now_ms,
                    };
                    let verified = self
                        .dispatched
                        .verify_publication(&authority, &current.runtime, &current.agents)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    let reopen = VerifiedReviveBatch {
                        sandbox: current.sandbox,
                        agents: current.agents,
                        runtime: authority.runtime,
                        handle: current.runtime,
                        renewed_credential: self.renewed_credential,
                        verified,
                    };
                    let mutation = reopen.prepare_publication(at)?;
                    followup = Some(mutation.sandbox.pending_followup_update().is_some());
                    let attachments = reopen
                        .agents
                        .iter()
                        .filter_map(|agent| {
                            reopen
                                .verified
                                .attachment_identity(&agent.id)
                                .map(|identity| (agent.id.clone(), identity))
                        })
                        .collect();
                    let reopen_slots = reopen
                        .verified
                        .outcomes()
                        .iter()
                        .map(|(position, _)| position.id.clone())
                        .collect();
                    Ok((
                        mutation,
                        reopen.verified.acknowledged_tombstones().to_vec(),
                        attachments,
                        Some(reopen_slots),
                    ))
                },
            )
            .await?;
        Ok((published, followup))
    }
}

/// Op 7 is committed. Admit its retained Op 8 target in a separate
/// transaction and wake the dispatcher. A deferred or failed attempt keeps the
/// target on the Active row, and the reconciler continues it.
async fn continue_image_update(store: &MongoSandboxStore, ctx: &OperationContext) {
    if let Err(error) = store
        .core()
        .continue_image_update_followup(store, &ctx.sandbox_id, &ctx.lease.owner_member)
        .await
    {
        tracing::warn!(
            sandbox_id = %ctx.sandbox_id,
            revive_operation_id = %ctx.lease.op_id,
            error = %error,
            "image update follow-up admission failed; the reconciler continues it"
        );
    }
}
