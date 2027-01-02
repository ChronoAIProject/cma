//! A prepared Create's rollback authority: the fenced parent, its exact
//! claimed preparation and the compute cleanup checkpoint, all recorded under
//! the original operation. The prepared Home and cold POST journal are not
//! touched, so Home equality with the preparation keeps holding.
use super::{claimed, prepared_create_lineage, unavailable};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::native_create::PreparedCreateLineage;
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::prepared_create_store_rules::{
    prepared_checkpoint_cas, prepared_rollback_read_allowed, PreparedCheckpointObservation,
    PreparedCheckpointStep,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};

/// The validated compute cleanup checkpoint of a prepared Create rollback.
use cma_core_store::create_rollback::terminal_receipt::PREPARED_CLAIM_CLEANUP;

// formal: blocked — The read-authorization rule selects the Prepared rollback phase before the guarded BSON selector is rendered. | BSON encoder | fenced_timeout::prepared_create_store_rules::prepared_rollback_read_allowed | prepared_rollback_refuses_the_wrong_kind_or_phase_before_database_access
fn authority(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    if !prepared_rollback_read_allowed(ctx.lease.op_kind, ctx.lease.phase) {
        return Err(SandboxStoreError::Conflict);
    }
    crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        OpExecPhase::FencingRollback,
        true,
    )
}

fn cleanup_authority(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let observation = PreparedCheckpointObservation::<()>::Phase(ctx.lease.phase);
    if prepared_checkpoint_cas(observation) != PreparedCheckpointStep::BuildPhaseSelector {
        return Err(SandboxStoreError::Conflict);
    }
    let phase = crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        OpExecPhase::FencingRollback,
        true,
    )?;
    let observation = PreparedCheckpointObservation::<()>::Kind(ctx.lease.op_kind);
    match prepared_checkpoint_cas(observation) {
        PreparedCheckpointStep::Prepared => Ok(phase),
        PreparedCheckpointStep::DetachedOnly => Ok(doc! {
            "$and": [
                phase,
                { crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY: { "$type": "object" } },
            ]
        }),
        _ => Err(SandboxStoreError::Conflict),
    }
}

fn corrupt(error: impl ToString) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

fn prepared_checkpoint(row: &Document) -> Result<Option<NativePoolCleanup>, SandboxStoreError> {
    match row.get(PREPARED_CLAIM_CLEANUP) {
        None => Ok(None),
        Some(Bson::Document(value)) => {
            let cleanup: NativePoolCleanup =
                mongodb::bson::deserialize_from_document(value.clone()).map_err(corrupt)?;
            cleanup.validate().map_err(corrupt)?;
            Ok(Some(cleanup))
        }
        Some(_) => Err(corrupt("prepared Claim cleanup checkpoint is invalid")),
    }
}

impl MongoSandboxStore {
    /// One majority snapshot of the fenced parent, its exact claimed
    /// preparation and the current cleanup checkpoint.
    pub(crate) async fn read_prepared_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<
        Option<(Sandbox, PreparedCreateLineage, Option<NativePoolCleanup>)>,
        SandboxStoreError,
    > {
        let filter = authority(ctx)?;
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(row) = self
            .sandboxes
            .find_one(filter)
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let parent = crate::store::sandboxes::read_sandbox(&row)?;
        let checkpoint = prepared_checkpoint(&row)?;
        let Some(record) = claimed(self, &parent, &mut session).await? else {
            return Ok(None);
        };
        Ok(Some((parent, prepared_create_lineage(record)?, checkpoint)))
    }

    /// Read a cold Create's detached WPv2 claim authority under its Phase R fence.
    pub(crate) async fn read_detached_v2_create_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<
        Option<(
            Sandbox,
            crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority,
            Option<NativePoolCleanup>,
        )>,
        SandboxStoreError,
    > {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
            return Ok(None);
        }
        let filter = cleanup_authority(ctx)?;
        let Some(row) = self
            .sandboxes
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let parent = crate::store::sandboxes::read_sandbox(&row)?;
        crate::store::warm_pools_v2::detached_home::validate_row(&row, &parent)?;
        let detached_doc = row
            .get_document(crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY)
            .map_err(corrupt)?;
        let detached: crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority =
            mongodb::bson::deserialize_from_document(detached_doc.clone()).map_err(corrupt)?;
        let checkpoint = prepared_checkpoint(&row)?;
        Ok(Some((parent, detached, checkpoint)))
    }

    /// `None` once the original Phase R authority no longer holds.
    pub(crate) async fn prepared_claim_cleanup(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Option<NativePoolCleanup>>, SandboxStoreError> {
        self.sandboxes
            .find_one(cleanup_authority(ctx)?)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .map(|row| prepared_checkpoint(&row))
            .transpose()
    }

    /// Replace exactly `prior` under the current Phase R authority.
    pub(crate) async fn checkpoint_prepared_claim_cleanup(
        &self,
        ctx: &OperationContext,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> Result<bool, SandboxStoreError> {
        next.validate().map_err(corrupt)?;
        let encode = |cleanup: &NativePoolCleanup| {
            mongodb::bson::serialize_to_document(cleanup).map_err(corrupt)
        };
        let recorded = match prepared_checkpoint_cas(PreparedCheckpointObservation::Prior(prior)) {
            PreparedCheckpointStep::RequireOriginal(prior) => {
                doc! {PREPARED_CLAIM_CLEANUP: encode(prior)?}
            }
            PreparedCheckpointStep::RequireAbsent => {
                doc! {PREPARED_CLAIM_CLEANUP: {"$exists": false}}
            }
            _ => unreachable!("a prior checkpoint only selects its exact comparison"),
        };
        let result = self
            .sandboxes
            .update_one(
                doc! {"$and": [cleanup_authority(ctx)?, recorded]},
                doc! {"$set": {PREPARED_CLAIM_CLEANUP: encode(next)?}},
            )
            .write_concern(WriteConcern::majority())
            .await
            .map_err(unavailable)?;
        let observation = PreparedCheckpointObservation::<()>::WriteMatched(result.matched_count);
        Ok(prepared_checkpoint_cas(observation) == PreparedCheckpointStep::Applied)
    }
}
