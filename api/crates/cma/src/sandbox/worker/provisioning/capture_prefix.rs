//! Read the parent and qualify the original detached rollback checkpoint.

use cma_core_store::create_rollback::detached_checkpoint::{
    detached_capture_matches, detached_checkpoint_matches,
};
use cma_operation_runner::fenced_timeout::provision_capture_prefix::{
    CapturePrefixAction, CapturePrefixObservation, LegacyCaptureAction, LegacyCaptureObservation,
    provision_capture_legacy, provision_capture_prefix,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_checkpoint_member;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::agent_sandbox::NativePoolCleanup;

use super::{
    DetachedHomeAuthority, ExecError, MongoSandboxStore, OperationContext, ProvisionCheckpoint,
    QuiescenceProof, SandboxWorker,
};

pub(super) struct CapturedRollbackPrefix {
    pub(super) parent: Sandbox,
    pub(super) home_dispatched: bool,
    pub(super) detached_home: Option<DetachedHomeAuthority>,
    pub(super) detached_cleanup: Option<NativePoolCleanup>,
}

// formal: blocked — Reread the parent and any Cold detached checkpoint under the rollback fence. | async MongoDB reads | provision_capture_prefix selects the original reads and propagates their errors. A captured detached checkpoint must pass the applicable authority check and exact provider readback. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
pub(super) async fn capture_rollback_prefix(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    proof: &QuiescenceProof,
    provider: Option<&ProvisionCheckpoint>,
) -> Result<Option<CapturedRollbackPrefix>, ExecError> {
    use CapturePrefixAction as Action;
    use CapturePrefixObservation as Observation;

    let mut observed = Observation::Proof(proof.matches(ctx));
    loop {
        observed = match provision_capture_prefix(observed) {
            Action::MismatchedProof => return Err(ExecError::MismatchedProof),
            Action::ReadParent => Observation::Parent(
                ctx.lease.op_kind,
                store.read_rollback_create(ctx).await,
                provider,
            ),
            Action::ReadDetached(parent) => {
                let detached = store
                    .read_detached_v2_create_rollback(ctx)
                    .await
                    .map(|result| {
                        result.map(|(row, authority, cleanup)| ((row, authority), cleanup))
                    });
                Observation::Detached(
                    parent,
                    detached,
                    worker.config.provision_engine_enabled,
                    provider,
                )
            }
            Action::CheckEngine(parent, (detached_parent, detached), cleanup, provider) => {
                let matches = detached_capture_matches(
                    parent.0.revision,
                    detached_parent.revision,
                    &detached,
                    &cleanup,
                );
                Observation::Qualified(
                    parent,
                    (detached_parent, detached),
                    cleanup,
                    matches,
                    provider,
                )
            }
            Action::CheckLegacy(parent, (detached_parent, detached), cleanup, provider) => {
                let matches = legacy_detached_capture_matches(
                    parent.0.revision,
                    detached_parent.revision,
                    &detached,
                    &cleanup,
                );
                Observation::Qualified(
                    parent,
                    (detached_parent, detached),
                    cleanup,
                    matches,
                    provider,
                )
            }
            Action::CompareDetached(parent, (detached_parent, detached), cleanup, proved) => {
                let matches = detached_checkpoint_matches(
                    proved.revision,
                    &proved.authority,
                    &proved.cleanup,
                    Some((detached_parent.revision, &detached, Some(&cleanup))),
                );
                Observation::Compared(parent, (detached_parent, detached), cleanup, matches)
            }
            Action::Captured((parent, home_dispatched), detached) => {
                let (detached_home, detached_cleanup) = detached
                    .map(|((_, authority), cleanup)| (authority, cleanup))
                    .unzip();
                return Ok(Some(CapturedRollbackPrefix {
                    parent,
                    home_dispatched,
                    detached_home,
                    detached_cleanup,
                }));
            }
            Action::Pending => return Ok(None),
            Action::Refuse(error) => return Err(ExecError::from(error)),
        };
    }
}

// formal: blocked — Qualify the legacy detached checkpoint with the unchanged Claim comparison. | structural equality on the original Layer 3 NativePoolClaim | provision_capture_legacy gates the comparison and provision_checkpoint_member checks the actual member only after exact Claim equality. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
fn legacy_detached_capture_matches(
    parent_revision: u64,
    detached_revision: u64,
    detached: &DetachedHomeAuthority,
    cleanup: &NativePoolCleanup,
) -> bool {
    use LegacyCaptureAction as Action;
    use LegacyCaptureObservation as Observation;

    let mut observed = Observation::Revision(parent_revision, detached_revision);
    loop {
        observed = match provision_capture_legacy(observed) {
            Action::ReadOrigin => {
                Observation::Origin(detached.home_receipt.native_authority.as_deref())
            }
            Action::CompareClaim(origin) => {
                Observation::Claim(origin, cleanup.claim.as_ref() == Some(&origin.claim))
            }
            Action::CheckMember(origin) => Observation::Member(provision_checkpoint_member(
                (detached.sandbox_name.as_str(), origin.sandbox_uid.as_str()),
                &cleanup.members,
            )),
            Action::Accepted => return true,
            Action::Refused => return false,
        };
    }
}
