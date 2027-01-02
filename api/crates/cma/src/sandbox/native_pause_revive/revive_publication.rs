//! Publish a verified same-image Revive batch, then continue the image update
//! that Op 7 retained for its Active row.

use cma_operation_runner::fenced_timeout::revive_rules::{
    revive_guarded_publication, revive_publication_credential_matches,
};
use layer2_core::sandbox::store::SandboxStoreError;

use super::super::reopen_owned::{ReopenAttempt, ReopenAuthority};
use super::{RetainedReviveBatch, VerifiedReviveBatch};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

impl RetainedReviveBatch {
    // formal: blocked — Apply the confirmed write and selected continuation using the same held owner epoch. | MongoDB and follow-up admission awaits | fenced_timeout::revive_rules::revive_continues_image_update chooses whether the already admitted target may continue. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::mixed_revive_publication_continues_the_retained_update_on_two_mib_workers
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

    // formal: open — The credential comparison and verified receipt precede the successor writer; the complete publication plan is still due.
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
                    let credential_matches = revive_publication_credential_matches(
                        &current.sandbox.credential,
                        &self.credential,
                        current.credential_renewal,
                        self.renewed_credential.as_ref().map(|authority| authority.generation),
                        |stored, prepared| stored == prepared,
                    );
                    let prepared = revive_guarded_publication(
                        credential_matches,
                        SandboxStoreError::Conflict,
                        || {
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
                            Ok(VerifiedReviveBatch {
                                sandbox: current.sandbox,
                                agents: current.agents,
                                runtime: authority.runtime,
                                handle: current.runtime,
                                renewed_credential: self.renewed_credential,
                                verified,
                            })
                        },
                        |reopen| {
                            let mutation = reopen.prepare_publication(at)?;
                            let attachments = reopen.verified.revive_attachments(&reopen.agents);
                            let reopen_slots = reopen.verified.outcomes().iter()
                                .map(|(position, _)| position.id.clone())
                                .collect();
                            Ok((
                                mutation,
                                reopen.verified.acknowledged_tombstones().to_vec(),
                                attachments,
                                Some(reopen_slots),
                            ))
                        },
                    )?;
                    followup = Some(prepared.0.sandbox.pending_followup_update().is_some());
                    Ok(prepared)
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
        .continue_image_update_followup(&ctx.sandbox_id, &ctx.lease.owner_member)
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
