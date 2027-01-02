//! Read the provider handover after the original rollback Home is qualified.

use cma_core_store::create_rollback::detached_checkpoint::cold_checkpoint_matches;
use cma_operation_runner::fenced_timeout::provision_provider_handover::{
    provision_provider_handover, CleanupComparison, ProviderHandover as Observation,
    ProviderHandoverAction as Action,
};
use layer3_adapter::agent_sandbox::retained_native_cleanup_matches;

use super::{
    provider_rollback, AllocationResource, CreateRollbackReceipt, DetachedHomeAuthority, ExecError,
    MongoSandboxStore, NativePoolCleanup, OperationContext, ProvisionCheckpoint, QuiescenceProof,
    RollbackHome, Sandbox, SandboxStoreError, SandboxWorker,
};

pub(super) struct RollbackHandover {
    pub(super) proof: QuiescenceProof,
    pub(super) parent: Sandbox,
    pub(super) observed_home: Option<RollbackHome>,
    pub(super) detached_home: Option<DetachedHomeAuthority>,
    pub(super) detached_cleanup: Option<NativePoolCleanup>,
    pub(super) confirmed: Option<NativePoolCleanup>,
    pub(super) provider: Option<ProvisionCheckpoint>,
}

// formal: blocked — Execute the selected provider and Store reads under the original rollback context. | async provider and MongoDB effects | provision_provider_handover selects each read and qualifies the original cleanup before the startup read or receipt. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::native_prepared_guard_tests::provider_handover::prepared_provider_handover_keeps_the_original_checkpoint_after_legacy_takeover
pub(super) async fn capture_provider_handover(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    input: RollbackHandover,
) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
    let RollbackHandover {
        proof,
        parent,
        observed_home,
        detached_home,
        detached_cleanup,
        confirmed,
        provider,
    } = input;
    let kind = ctx.lease.op_kind;
    let mut observed = Observation::Begin {
        kind,
        detached: detached_cleanup,
        prepared: confirmed,
    };
    loop {
        observed = match provision_provider_handover(observed, compare_cleanup) {
            Action::CheckNativeHome => Observation::NativeHome(
                parent
                    .lifecycle
                    .home
                    .as_deref()
                    .and_then(|home| home.native_pool.as_deref()),
            ),
            Action::ReadJournal => {
                Observation::Journaled(store.has_journaled_cold_allocation(ctx).await)
            }
            Action::OpenClaim => Observation::JournalOpened(provider_rollback(store, ctx, &parent)),
            Action::ReadClaim((rollback, journal)) => Observation::Claim(
                journal
                    .fenced_post(&rollback, AllocationResource::Claim)
                    .await
                    .map(|row| row.map(|record| record.claim_cleanup))
                    .map_err(|_| {
                        SandboxStoreError::Unavailable(
                            "Create Claim cleanup journal is unavailable".into(),
                        )
                    }),
            ),
            Action::ReadPrepared(confirmed) => Observation::Prepared {
                confirmed,
                recorded: store
                    .prepared_claim_cleanup(ctx)
                    .await
                    .map(|row| (worker.prepared_create_engine_enabled(), row)),
            },
            Action::CompareJournal(cleanup) => Observation::Checkpoint {
                kind,
                journal: match &provider {
                    Some(ProvisionCheckpoint::Journal(proved)) => Some(proved.as_ref()),
                    _ => None,
                },
                cleanup,
            },
            Action::ReadStartup(cleanup) => {
                Observation::Startup(cleanup, store.read_rollback_startup(&parent).await)
            }
            Action::Captured(claim_cleanup, startup) => {
                return Ok(Some((
                    proof,
                    CreateRollbackReceipt {
                        parent,
                        startup,
                        observed_home,
                        detached_home,
                        claim_cleanup,
                    },
                )));
            }
            Action::Pending => return Ok(None),
            Action::Conflict => return Err(SandboxStoreError::Conflict.into()),
            Action::Refuse(error) => return Err(error.into()),
        };
    }
}

// formal: blocked — Compare the two actual provider values through their established equality boundaries. | provider collection traversal and legacy equality | Existing cleanup comparisons preserve the complete record, optional presence and ordered members. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::native_prepared_guard_tests::provider_handover::prepared_provider_handover_keeps_the_original_checkpoint_after_legacy_takeover
fn compare_cleanup(input: CleanupComparison<'_, NativePoolCleanup>) -> bool {
    match input {
        CleanupComparison::PreparedEngine(confirmed, recorded) => {
            retained_native_cleanup_matches(confirmed, recorded)
        }
        CleanupComparison::PreparedLegacy(confirmed, recorded) => recorded == confirmed,
        CleanupComparison::Journal(proved, observed) => cold_checkpoint_matches(proved, observed),
    }
}
