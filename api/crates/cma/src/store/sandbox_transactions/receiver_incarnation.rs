use super::{read_sandbox, signed, ApplyError, MongoSandboxPhases, MongoSandboxStore};
use crate::sandbox::worker::execution::persisted_sandbox_status;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use crate::store::work_schema::sandbox_phase_filter;
use crate::telemetry::work::lifecycle::TransactionPhase;
use cma_core_store::sandbox_transactions::phase_write::{finish_readback, PhaseWrite};
use cma_core_store::{
    sandbox_storage::receiver_incarnation_readback::{
        self, incarnation_field, receiver_owner_identity,
        rules::{
            receiver_bound_sandbox, receiver_durable_epoch, receiver_next_owner_epoch,
            receiver_owner_epoch_from_field, receiver_record_highest_epoch,
            receiver_reservation_is_valid, receiver_row_matches_reservation,
            ReceiverOwnerEpochField, ReceiverReservation, ReceiverWatermark,
            ReceiverWatermarkRefusal,
        },
        ReceiverReadbackDecoders, ReceiverReadbackRecord, CURRENT_OWNER, EXECUTING, ROLLBACK,
    },
    CoreStore,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::owner_protocol::{
    SandboxOwnerRecord, SandboxOwnerWatermark, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::{wire::v4::RuntimeIdentity, RuntimeHandle};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

const READBACK: ReceiverReadbackDecoders<ReceiverIncarnation> = ReceiverReadbackDecoders {
    incarnation: read_incarnation,
    validate_row: validate_incarnation_row,
    record: ReceiverIncarnation::readback_record,
    highest_epoch: ReceiverIncarnation::highest_epoch,
    owner_epoch: read_epoch,
    persisted_status: persisted_sandbox_status,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReceiverIncarnation {
    operation_id: String,
    operation_fence: i64,
    phase: OpExecPhase,
    member: String,
    revision: i64,
    runtime_id: String,
    generation: i64,
    home_identity: String,
    predecessor_epoch: Option<i64>,
    reserved_epoch: Option<i64>,
    binding: Option<ReceiverBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiverBinding {
    owner: SandboxTransportOwner,
    watermark: Option<SandboxOwnerWatermark>,
}

#[derive(Clone, Copy)]
pub(crate) struct ReceiverIncarnationTarget<'a> {
    pub(crate) revision: u64,
    pub(crate) runtime_id: &'a str,
    pub(crate) generation: u64,
    pub(crate) home_identity: &'a str,
}

impl ReceiverIncarnation {
    fn readback_record(&self) -> ReceiverReadbackRecord<'_> {
        ReceiverReadbackRecord {
            operation_id: &self.operation_id,
            operation_fence: self.operation_fence,
            phase: self.phase,
            member: &self.member,
            runtime_id: &self.runtime_id,
            owner: self.binding.as_ref().map(|binding| &binding.owner),
        }
    }

    fn same_leg(&self, other: &Self) -> bool {
        self.operation_id == other.operation_id
            && self.operation_fence == other.operation_fence
            && self.phase == other.phase
            && self.member == other.member
    }

    fn matches(&self, other: &Self) -> bool {
        self.same_leg(other)
            && self.revision == other.revision
            && self.runtime_id == other.runtime_id
            && self.generation == other.generation
            && self.home_identity == other.home_identity
    }

    pub(crate) fn is_bound(&self) -> bool {
        self.binding.is_some()
    }

    fn highest_epoch(&self) -> Option<i64> {
        receiver_record_highest_epoch(
            self.predecessor_epoch,
            self.reserved_epoch,
            self.binding.as_ref().map(|binding| {
                i64::try_from(binding.owner.epoch).expect("validated receiver epoch")
            }),
        )
    }

    fn select_owner(
        &self,
        receiver: &RuntimeIdentity,
        watermark: Option<&SandboxOwnerWatermark>,
    ) -> Result<SandboxTransportOwner, SandboxStoreError> {
        if self.generation as u64 != receiver.generation
            || self.home_identity != receiver.home_identity
        {
            return Err(SandboxStoreError::Conflict);
        }
        let observation = match watermark {
            Some(watermark) => {
                watermark.validate_receiver(receiver).map_err(corrupt)?;
                match &watermark.record {
                    SandboxOwnerRecord::Absent => ReceiverWatermark::Absent,
                    SandboxOwnerRecord::Present { retired, owner } => ReceiverWatermark::Present {
                        retired: *retired,
                        epoch: owner.epoch,
                    },
                }
            }
            None => ReceiverWatermark::Unobserved,
        };
        let durable = receiver_durable_epoch(observation, self.predecessor_epoch).map_err(
            |error| match error {
                ReceiverWatermarkRefusal::Retired => SandboxStoreError::Conflict,
                ReceiverWatermarkRefusal::Missing => SandboxStoreError::Unavailable(
                    "missing authenticated Sandbox ownership watermark".into(),
                ),
            },
        )?;
        let durable = signed(durable, "Home owner epoch").map_err(corrupt)?;
        let epoch = receiver_next_owner_epoch(durable, self.reserved_epoch)
            .ok_or_else(|| corrupt("Home owner epoch is exhausted"))?;
        let owner = SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: receiver.clone(),
            instance_id: self.member.clone(),
            epoch: epoch as u64,
        };
        owner.validate().map_err(corrupt)?;
        Ok(owner)
    }
}

impl MongoSandboxStore {
    pub(crate) async fn refresh_incarnation_context(
        &self,
        previous: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.core()
            .refresh_incarnation_context(previous, &READBACK)
            .await
    }

    pub(crate) async fn bound_receiver_matches(
        &self,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
    ) -> Result<bool, SandboxStoreError> {
        self.core()
            .bound_receiver_matches(ctx, handle, receiver, &READBACK)
            .await
    }

    pub(crate) fn bound_receiver_matches_row(
        row: &Document,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
    ) -> Result<bool, SandboxStoreError> {
        CoreStore::bound_receiver_matches_row(row, ctx, handle, receiver, &READBACK)
    }

    /// Reserve the successor epoch before dispatching provider work. The
    /// current owner's epoch remains available to quiesce the original boot.
    pub(crate) async fn reserve_receiver_incarnation(
        &self,
        ctx: &OperationContext,
        target: ReceiverIncarnationTarget<'_>,
    ) -> Result<ReceiverIncarnation, SandboxStoreError> {
        let proposed = ReceiverIncarnation {
            operation_id: ctx.lease.op_id.clone(),
            operation_fence: signed(ctx.lease.op_fence, "operation fence").map_err(corrupt)?,
            phase: ctx.lease.phase,
            member: ctx.lease.owner_member.clone(),
            revision: signed(target.revision, "Sandbox revision").map_err(corrupt)?,
            runtime_id: target.runtime_id.into(),
            generation: signed(target.generation, "receiver generation").map_err(corrupt)?,
            home_identity: target.home_identity.into(),
            predecessor_epoch: None,
            reserved_epoch: None,
            binding: None,
        };
        self.write_incarnation(ctx, &proposed, IncarnationWrite::Reserve)
            .await
    }

    /// Bind the first verified boot before constructing an ownership request.
    /// The returned owner is usable only under the same live operation fence.
    pub(crate) async fn bind_receiver_incarnation(
        &self,
        ctx: &OperationContext,
        reservation: &ReceiverIncarnation,
        runtime_id: &str,
        receiver: &RuntimeIdentity,
        watermark: Option<&SandboxOwnerWatermark>,
    ) -> Result<SandboxTransportOwner, SandboxStoreError> {
        if receiver.sandbox_id != ctx.sandbox_id.as_str() || runtime_id != reservation.runtime_id {
            return Err(SandboxStoreError::Conflict);
        }
        let bound = self
            .write_incarnation(
                ctx,
                reservation,
                IncarnationWrite::Bind(receiver, watermark),
            )
            .await?;
        bound
            .binding
            .map(|binding| binding.owner)
            .ok_or_else(|| corrupt("receiver incarnation has no boot binding"))
    }

    async fn write_incarnation(
        &self,
        ctx: &OperationContext,
        proposed: &ReceiverIncarnation,
        write: IncarnationWrite<'_>,
    ) -> Result<ReceiverIncarnation, SandboxStoreError> {
        let status = persisted_sandbox_status(ctx.lease.op_kind)?.as_str();
        let phases = self.sandbox_phases(status);
        let guard = incarnation_guard(status, ctx, proposed)?;
        let field = incarnation_field(ctx.lease.phase);
        let expected_epoch = (ctx.owner_epoch != 0)
            .then(|| signed(ctx.owner_epoch, "Sandbox owner epoch").map_err(corrupt))
            .transpose()?;
        let attempt = phases
            .run_phase_write(ctx, TransactionPhase::Admission, |phases, _, session| {
                let guard = guard.clone();
                let proposed = proposed.clone();
                let write = write.owned();
                Box::pin(async move {
                    phases
                        .stage_incarnation(session, guard, field, proposed, expected_epoch, write)
                        .await
                })
            })
            .await?;
        match attempt {
            PhaseWrite::Known(Confirmed::Applied(record) | Confirmed::Replayed(record)) => {
                let receipt = incarnation_receipt(&guard, field, &record)?;
                let row = self
                    .sandboxes
                    .find_one(receipt)
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                    .ok_or(SandboxStoreError::Conflict)?;
                validate_incarnation_row(&row, &record)?;
                Ok(record)
            }
            PhaseWrite::Known(Confirmed::StaleFence | Confirmed::Superseded) => {
                Err(SandboxStoreError::Conflict)
            }
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
                let result = async {
                    let receipt = incarnation_receipt(&guard, field, &applied)?;
                    let row = self
                        .read_sandbox_operation_commit(&session, receipt, error)
                        .await?;
                    validate_incarnation_row(&row, &applied)?;
                    Ok(applied)
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum IncarnationWrite<'a> {
    Reserve,
    Bind(&'a RuntimeIdentity, Option<&'a SandboxOwnerWatermark>),
}

enum OwnedIncarnationWrite {
    Reserve,
    Bind(RuntimeIdentity, Option<Box<SandboxOwnerWatermark>>),
}

impl IncarnationWrite<'_> {
    fn owned(self) -> OwnedIncarnationWrite {
        match self {
            Self::Reserve => OwnedIncarnationWrite::Reserve,
            Self::Bind(receiver, watermark) => {
                OwnedIncarnationWrite::Bind(receiver.clone(), watermark.cloned().map(Box::new))
            }
        }
    }
}

impl MongoSandboxPhases<'_> {
    async fn stage_incarnation(
        &self,
        session: &mut ClientSession,
        guard: Document,
        field: &str,
        mut proposed: ReceiverIncarnation,
        expected_epoch: Option<i64>,
        write: OwnedIncarnationWrite,
    ) -> Result<Confirmed<ReceiverIncarnation>, ApplyError> {
        let domain = ApplyError::Domain;
        let Some(row) = self
            .store
            .sandboxes
            .find_one(guard.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        validate_incarnation_row(&row, &proposed).map_err(domain)?;
        let current_epoch = read_epoch(&row).map_err(domain)?;
        let existing = read_incarnation(&row, field).map_err(domain)?;
        if let Some(existing) = existing
            .as_ref()
            .filter(|record| record.same_leg(&proposed))
        {
            if !existing.matches(&proposed) {
                return Ok(Confirmed::Superseded);
            }
            if let Some(binding) = &existing.binding {
                let replay = match &write {
                    OwnedIncarnationWrite::Reserve => true,
                    OwnedIncarnationWrite::Bind(receiver, _) => *receiver == binding.owner.runtime,
                };
                if !replay
                    || (expected_epoch != existing.predecessor_epoch
                        && expected_epoch != current_epoch)
                    || current_epoch != Some(binding.owner.epoch as i64)
                    || row.get(CURRENT_OWNER) != Some(&value(&binding.owner).map_err(domain)?)
                {
                    return Ok(Confirmed::Superseded);
                }
                return Ok(Confirmed::Replayed(existing.clone()));
            }
            if existing.predecessor_epoch != current_epoch {
                return Ok(Confirmed::Superseded);
            }
            if matches!(write, OwnedIncarnationWrite::Reserve) {
                return Ok(Confirmed::Replayed(existing.clone()));
            }
        }

        if current_epoch != expected_epoch {
            return Ok(Confirmed::Superseded);
        }
        let mut changes = Document::new();
        match write {
            OwnedIncarnationWrite::Reserve => {
                proposed.predecessor_epoch = current_epoch;
                let highest = [
                    existing,
                    read_incarnation(
                        &row,
                        if field == EXECUTING {
                            ROLLBACK
                        } else {
                            EXECUTING
                        },
                    )
                    .map_err(domain)?,
                ]
                .iter()
                .flatten()
                .filter(|record| record.home_identity == proposed.home_identity)
                .filter_map(ReceiverIncarnation::highest_epoch)
                .chain(current_epoch)
                .max();
                proposed.reserved_epoch = highest
                    .map(|epoch| {
                        epoch
                            .checked_add(1)
                            .ok_or_else(|| corrupt("Sandbox owner epoch is exhausted"))
                    })
                    .transpose()
                    .map_err(domain)?;
            }
            OwnedIncarnationWrite::Bind(receiver, watermark) => {
                if existing.as_ref() != Some(&proposed) {
                    return Ok(Confirmed::Superseded);
                }
                let owner = proposed
                    .select_owner(&receiver, watermark.as_deref())
                    .map_err(domain)?;
                changes.insert("owner_epoch", owner.epoch as i64);
                changes.insert(CURRENT_OWNER, value(&owner).map_err(domain)?);
                proposed.binding = Some(ReceiverBinding {
                    owner,
                    watermark: watermark.map(|value| *value),
                });
            }
        }
        changes.insert(field, value(&proposed).map_err(domain)?);
        let mut guards = vec![guard];
        for name in ["owner_epoch", EXECUTING, ROLLBACK, CURRENT_OWNER] {
            guards.push(exact_field(&row, name));
        }
        let mutation = self
            .store
            .sandboxes
            .update_one(doc! {"$and": guards}, doc! {"$set": changes})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if mutation.matched_count != 1 {
            return Ok(Confirmed::Superseded);
        }
        Ok(Confirmed::Applied(proposed))
    }
}

fn incarnation_guard(
    status: &str,
    ctx: &OperationContext,
    proposed: &ReceiverIncarnation,
) -> Result<Document, SandboxStoreError> {
    let generation = match (ctx.lease.op_kind, ctx.lease.phase) {
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback) => {
            ctx.runtime_generation.checked_add(1)
        }
        (_, OpExecPhase::Executing) => Some(ctx.runtime_generation),
        _ => None,
    };
    if ctx.resource != OperationResource::Sandbox
        || proposed.operation_id != ctx.lease.op_id
        || proposed.member != ctx.lease.owner_member
        || proposed.operation_fence as u64 != ctx.lease.op_fence
        || proposed.phase != ctx.lease.phase
        || generation != Some(proposed.generation as u64)
        || proposed.runtime_id.is_empty()
        || !layer3_adapter::valid_home_identity(&proposed.home_identity)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut filter = sandbox_phase_filter(status, ctx, ctx.lease.phase, true)?;
    filter.remove("owner_epoch");
    let guards = filter
        .get_document_mut("$expr")
        .map_err(corrupt)?
        .get_array_mut("$and")
        .map_err(corrupt)?;
    let epoch_guard = guards
        .iter()
        .position(|guard| {
            guard
                .as_document()
                .and_then(|condition| condition.get_array("$in").ok())
                .and_then(|args| args.first())
                == Some(&Bson::Document(doc! {"$type": "$owner_epoch"}))
        })
        .ok_or_else(|| corrupt("phase predicate lost its owner epoch guard"))?;
    guards.remove(epoch_guard);
    filter.insert("revision", proposed.revision);
    Ok(filter)
}

fn validate_incarnation_row(
    row: &Document,
    incarnation: &ReceiverIncarnation,
) -> Result<(), SandboxStoreError> {
    let sandbox = read_sandbox(row)?;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::Conflict)?;
    let home_identity = home.identity().map_err(corrupt)?;
    let retained_runtime = sandbox
        .retained_runtime_binding()
        .map(|binding| binding.runtime_id.as_str());
    if !receiver_row_matches_reservation(
        &incarnation.home_identity,
        incarnation.revision,
        &incarnation.runtime_id,
        &home_identity,
        sandbox.revision,
        retained_runtime,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn incarnation_receipt(
    guard: &Document,
    field: &'static str,
    incarnation: &ReceiverIncarnation,
) -> Result<Document, SandboxStoreError> {
    let mut filter = guard.clone();
    filter.insert(field, value(incarnation)?);
    if let Some(binding) = &incarnation.binding {
        filter.insert("owner_epoch", binding.owner.epoch as i64);
        filter.insert(CURRENT_OWNER, value(&binding.owner)?);
    } else {
        filter.insert("owner_epoch", incarnation.predecessor_epoch);
    }
    Ok(filter)
}

fn read_incarnation(
    row: &Document,
    field: &str,
) -> Result<Option<ReceiverIncarnation>, SandboxStoreError> {
    let Some(record) = row.get(field) else {
        return Ok(None);
    };
    let incarnation: ReceiverIncarnation =
        bson::deserialize_from_bson(record.clone()).map_err(corrupt)?;
    if !receiver_reservation_is_valid(&ReceiverReservation {
        operation_id: &incarnation.operation_id,
        operation_fence: incarnation.operation_fence,
        member: &incarnation.member,
        revision: incarnation.revision,
        generation: incarnation.generation,
        predecessor_epoch: incarnation.predecessor_epoch,
        reserved_epoch: incarnation.reserved_epoch,
    }) {
        return Err(corrupt("invalid Sandbox receiver incarnation reservation"));
    }
    if let Some(binding) = &incarnation.binding {
        let selected =
            incarnation.select_owner(&binding.owner.runtime, binding.watermark.as_ref())?;
        let invalid_binding = || corrupt("invalid Sandbox receiver incarnation binding");
        let sandbox_id = receiver_bound_sandbox(
            &receiver_owner_identity(&binding.owner),
            &receiver_owner_identity(&selected),
        )
        .ok_or_else(invalid_binding)?;
        if row.get_str("_id").map_err(corrupt)? != sandbox_id {
            return Err(invalid_binding());
        }
    }
    Ok(Some(incarnation))
}

pub(in crate::store) fn read_epoch(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    let field = match row.get("owner_epoch") {
        None | Some(Bson::Null) => ReceiverOwnerEpochField::Absent,
        Some(Bson::Int32(value)) => ReceiverOwnerEpochField::Int32(*value),
        Some(Bson::Int64(value)) => ReceiverOwnerEpochField::Int64(*value),
        _ => ReceiverOwnerEpochField::Other,
    };
    receiver_owner_epoch_from_field(field).map_err(|()| corrupt("invalid BSON Sandbox owner epoch"))
}

fn exact_field(row: &Document, field: &str) -> Document {
    match row.get(field) {
        Some(value) => doc! {"$expr": {"$eq": [format!("${field}"), {"$literal": value}]}},
        None => doc! {field: {"$exists": false}},
    }
}

fn value(value: &impl Serialize) -> Result<Bson, SandboxStoreError> {
    bson::serialize_to_bson(value).map_err(corrupt)
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

pub(in crate::store) fn epoch_after_reservations(
    row: &Document,
    proposed: u64,
) -> Result<u64, SandboxStoreError> {
    receiver_incarnation_readback::epoch_after_reservations(row, proposed, &READBACK)
}
