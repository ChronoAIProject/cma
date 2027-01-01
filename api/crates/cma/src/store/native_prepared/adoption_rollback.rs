//! A prepared Create's rollback authority: the fenced parent, its exact
//! claimed preparation and the compute cleanup checkpoint, all recorded under
//! the original operation. The prepared Home and cold POST journal are not
//! touched, so Home equality with the preparation keeps holding.
use super::{claimed, prepared_create_lineage, unavailable};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::native_create::PreparedCreateLineage;
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_pools::member_custody::{claim_cleanup, ClaimCleanup};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};

/// The validated compute cleanup checkpoint of a prepared Create rollback.
use cma_core_store::create_rollback::terminal_receipt::PREPARED_CLAIM_CLEANUP;

// formal: blocked — Filter the Sandbox of a prepared Create that rolls back. | mongodb::bson::Document | cma_pools::member_custody::claim_cleanup decides. Every other operation or phase is a conflict. | store::native_prepared::adoption::rollback::tests::only_the_rollback_of_a_create_may_clean_up_its_claim
fn authority(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    if claim_cleanup(ctx.lease.op_kind, ctx.lease.phase) != ClaimCleanup::Prepared {
        return Err(SandboxStoreError::Conflict);
    }
    crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        OpExecPhase::FencingRollback,
        true,
    )
}

// formal: blocked — Filter the Sandbox of a Create that may clean up its claim. | mongodb::bson::Document | cma_pools::member_custody::claim_cleanup decides, and every answer has its own arm. A cold Create also needs the record of its detached Home. | store::native_prepared::adoption::rollback::tests::only_the_rollback_of_a_create_may_clean_up_its_claim
fn cleanup_authority(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let cleanup = claim_cleanup(ctx.lease.op_kind, ctx.lease.phase);
    if cleanup == ClaimCleanup::Running {
        return Err(SandboxStoreError::Conflict);
    }
    let phase = crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        OpExecPhase::FencingRollback,
        true,
    )?;
    match cleanup {
        ClaimCleanup::Prepared => Ok(phase),
        ClaimCleanup::Detached => Ok(doc! {
            "$and": [
                phase,
                { crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY: { "$type": "object" } },
            ]
        }),
        ClaimCleanup::Running | ClaimCleanup::Foreign => Err(SandboxStoreError::Conflict),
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
        if claim_cleanup(ctx.lease.op_kind, ctx.lease.phase) != ClaimCleanup::Detached {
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
        let recorded = match prior {
            Some(prior) => doc! {PREPARED_CLAIM_CLEANUP: encode(prior)?},
            None => doc! {PREPARED_CLAIM_CLEANUP: {"$exists": false}},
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
        Ok(result.matched_count == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
    use crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::SandboxId;

    fn context(kind: MajorOpKind, phase: OpExecPhase) -> OperationContext {
        let mut lease =
            ActiveOpLease::successor(None, "create:sbx-1".into(), kind, "member-a".into(), 0)
                .unwrap();
        lease.phase = phase;
        OperationContext {
            sandbox_id: SandboxId("sbx-1".into()),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: 2,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "allocation-1".into(),
                claim: None,
                controller: None,
            },
        }
    }

    #[test]
    fn only_the_rollback_of_a_create_may_clean_up_its_claim() {
        use MajorOpKind::*;
        let conflict = || Err(SandboxStoreError::Conflict);
        for kind in [
            ClaimPreparedSandbox,
            ProvisionSandbox,
            CreateWorkspace,
            RemoveWorkspace,
            StartAgent,
            Turn,
            StopAgent,
            RestartAgent,
            DeleteAgent,
            PauseSandbox,
            ReviveSandbox,
            UpdateSandboxImage,
            RetireSandbox,
        ] {
            let running = context(kind, OpExecPhase::Executing);
            assert_eq!(authority(&running), conflict(), "{kind:?}");
            assert_eq!(cleanup_authority(&running), conflict(), "{kind:?}");
            let ctx = context(kind, OpExecPhase::FencingRollback);
            let phase = crate::store::work_schema::sandbox_phase_filter(
                "provisioning",
                &ctx,
                OpExecPhase::FencingRollback,
                true,
            );
            let (prepared, cleanup) = match kind {
                ClaimPreparedSandbox => (phase.clone(), phase),
                ProvisionSandbox => (
                    conflict(),
                    phase.map(|phase| {
                        doc! {"$and": [phase, {DETACHED_AUTHORITY: {"$type": "object"}}]}
                    }),
                ),
                _ => (conflict(), conflict()),
            };
            assert_eq!(authority(&ctx), prepared, "{kind:?}");
            assert_eq!(cleanup_authority(&ctx), cleanup, "{kind:?}");
        }
    }
}
