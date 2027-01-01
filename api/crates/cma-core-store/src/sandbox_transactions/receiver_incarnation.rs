//! Reserve and bind the receiver of one Sandbox operation leg.

use super::operation_phase::{value, MeasuredPhase, SandboxPhaseStore};
use super::phase_write::{finish_readback, unavailable, PhaseWrite};
use super::receiver_incarnation_rules::{
    boot_matches_reservation, bound_row_matches, confirmed_record, expected_receiver_epoch,
    field_guard, next_reserved_epoch, other_incarnation_field, receiver_owner_epoch,
    receiver_receipt, receiver_step, reservation_admitted, BoundBoot, EpochExhausted,
    EpochOutOfRange, FieldGuard, HomeEpoch, OwnerEpochRefusal, ReceiverClaim, ReceiverOperation,
    ReceiverReceipt, ReceiverStep,
};
use super::ApplyError;
use crate::lifecycle_transaction::readback_rules::first_match;
use crate::sandbox_storage::receiver_incarnation_readback::{
    incarnation_field, receiver_owner_identity, receiver_runtime,
    rules::{
        match_decoded_receiver, receiver_bound_sandbox, receiver_owner_epoch_from_field,
        receiver_record_highest_epoch, receiver_reservation_is_valid,
        receiver_row_matches_reservation, ReceiverOwnerEpochField, ReceiverReservation,
        ReceiverWatermark,
    },
    ReceiverReadbackDecoders, ReceiverReadbackRecord, CURRENT_OWNER, EXECUTING, ROLLBACK,
};
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::owner_protocol::{
    SandboxOwnerRecord, SandboxOwnerWatermark, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

/// The caller's Sandbox decoder and the stored status of each operation kind.
pub trait ReceiverStore: SandboxPhaseStore + Sized {
    const READBACK: ReceiverReadbackDecoders<ReceiverIncarnation> = ReceiverReadbackDecoders {
        incarnation: read_incarnation,
        validate_row: validate_incarnation_row::<Self>,
        record: ReceiverIncarnation::readback_record,
        highest_epoch: ReceiverIncarnation::highest_epoch,
        owner_epoch: read_epoch,
        persisted_status: Self::persisted_status,
    };

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError>;

    fn persisted_status(kind: MajorOpKind) -> Result<SandboxStatus, SandboxStoreError>;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverIncarnation {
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
pub struct ReceiverIncarnationTarget<'a> {
    pub revision: u64,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
}

impl ReceiverIncarnation {
    // formal: blocked — Borrow the fields that identify the bound receiver. | Wire types without a Verus declaration | No choice here. Every field is passed on unchanged. | receiver_incarnation::a_record_is_viewed_with_every_deciding_field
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

    // formal: blocked — Borrow every field that decides about the record. | Wire types without a Verus declaration | No choice here. The complete pattern names each field once. | receiver_incarnation::a_record_is_viewed_with_every_deciding_field
    fn claim(&self) -> ReceiverClaim<'_, &SandboxTransportOwner> {
        let Self {
            operation_id,
            operation_fence,
            phase,
            member,
            revision,
            runtime_id,
            generation,
            home_identity,
            predecessor_epoch,
            reserved_epoch,
            binding,
        } = self;
        ReceiverClaim {
            operation_id,
            operation_fence: *operation_fence,
            phase: *phase,
            member,
            revision: *revision,
            runtime_id,
            generation: *generation,
            home_identity,
            predecessor_epoch: *predecessor_epoch,
            reserved_epoch: *reserved_epoch,
            bound: binding.as_ref().map(|binding| BoundBoot {
                owner: &binding.owner,
                epoch: binding.owner.epoch,
                runtime: receiver_runtime(&binding.owner.runtime),
            }),
        }
    }

    // formal: blocked — Tell whether the record already names a verified boot. | Wire types without a Verus declaration | No choice here. The caller decides what a bound record means. | receiver_incarnation::a_record_is_viewed_with_every_deciding_field
    pub fn is_bound(&self) -> bool {
        self.binding.is_some()
    }

    // formal: core — Name the highest epoch among the predecessor, the reservation and the bound owner. | sandbox_storage::receiver_incarnation_readback::rules::receiver_record_highest_epoch
    fn highest_epoch(&self) -> Option<i64> {
        receiver_record_highest_epoch(
            self.predecessor_epoch,
            self.reserved_epoch,
            self.binding.as_ref().map(|binding| {
                i64::try_from(binding.owner.epoch).expect("validated receiver epoch")
            }),
        )
    }

    // formal: core — Give the reserved receiver its next owner epoch and keep each refusal's own error. | Wire watermark and owner validation | observed_watermark reads the watermark after the receiver is known. | sandbox_transactions::receiver_incarnation_rules::receiver_owner_epoch
    fn select_owner(
        &self,
        receiver: &RuntimeIdentity,
        watermark: Option<&SandboxOwnerWatermark>,
    ) -> Result<SandboxTransportOwner, SandboxStoreError> {
        let epoch = receiver_owner_epoch(&self.claim(), &receiver_runtime(receiver), || {
            observed_watermark(receiver, watermark)
        })
        .map_err(owner_epoch_error)?;
        let owner = SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: receiver.clone(),
            instance_id: self.member.clone(),
            epoch,
        };
        owner.validate().map_err(corrupt)?;
        Ok(owner)
    }
}

// formal: blocked — Validate the watermark for its receiver and name the owner it recorded. | Wire types without a Verus declaration | Decided by sandbox_storage::receiver_incarnation_readback::rules::receiver_durable_epoch. | receiver_incarnation::a_selected_owner_keeps_each_refusal
fn observed_watermark(
    receiver: &RuntimeIdentity,
    watermark: Option<&SandboxOwnerWatermark>,
) -> Result<ReceiverWatermark, SandboxStoreError> {
    let Some(watermark) = watermark else {
        return Ok(ReceiverWatermark::Unobserved);
    };
    watermark.validate_receiver(receiver).map_err(corrupt)?;
    Ok(match &watermark.record {
        SandboxOwnerRecord::Absent => ReceiverWatermark::Absent,
        SandboxOwnerRecord::Present { retired, owner } => ReceiverWatermark::Present {
            retired: *retired,
            epoch: owner.epoch,
        },
    })
}

// formal: blocked — Give each refused owner epoch its original error. | String error text | Decided by sandbox_transactions::receiver_incarnation_rules::receiver_owner_epoch. | receiver_incarnation::each_refused_owner_epoch_keeps_its_error
pub fn owner_epoch_error(refusal: OwnerEpochRefusal<SandboxStoreError>) -> SandboxStoreError {
    match refusal {
        OwnerEpochRefusal::OtherReceiver | OwnerEpochRefusal::Retired => {
            SandboxStoreError::Conflict
        }
        OwnerEpochRefusal::Watermark(error) => error,
        OwnerEpochRefusal::Missing => SandboxStoreError::Unavailable(
            "missing authenticated Sandbox ownership watermark".into(),
        ),
        OwnerEpochRefusal::OutOfRange => corrupt("Home owner epoch exceeds the BSON integer range"),
        OwnerEpochRefusal::Exhausted => corrupt("Home owner epoch is exhausted"),
    }
}

impl CoreStore {
    /// Reserve the successor epoch before dispatching provider work. The
    /// current owner's epoch remains available to quiesce the original boot.
    // formal: blocked — Build the unbound record of this leg from the held operation. | BSON integer range and async write | No choice here. Decided by sandbox_transactions::receiver_incarnation_rules::reservation_admitted. | receiver_incarnation::a_refused_reservation_reads_no_row
    pub async fn reserve_receiver_incarnation<S: ReceiverStore>(
        &self,
        store: &S,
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
        self.write_incarnation(store, ctx, &proposed, IncarnationWrite::Reserve)
            .await
    }

    /// Bind the first verified boot before constructing an ownership request.
    /// The returned owner is usable only under the same live operation fence.
    // formal: core — Bind only a boot of the held Sandbox and the reserved runtime, and return its owner. | Async write | write_incarnation confirms the bound record and bound_owner reads its owner. | sandbox_transactions::receiver_incarnation_rules::boot_matches_reservation
    pub async fn bind_receiver_incarnation<S: ReceiverStore>(
        &self,
        store: &S,
        ctx: &OperationContext,
        reservation: &ReceiverIncarnation,
        runtime_id: &str,
        receiver: &RuntimeIdentity,
        watermark: Option<&SandboxOwnerWatermark>,
    ) -> Result<SandboxTransportOwner, SandboxStoreError> {
        if !boot_matches_reservation(
            ctx.sandbox_id.as_str(),
            &reservation.runtime_id,
            &receiver.sandbox_id,
            runtime_id,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let bound = self
            .write_incarnation(
                store,
                ctx,
                reservation,
                IncarnationWrite::Bind(receiver, watermark),
            )
            .await?;
        bound_owner(bound)
    }

    // formal: core — Return only the record that an applied or replayed write left and that the row still shows. | MongoDB driver and async closure | stage_incarnation decides the write. An unknown commit is read back under its own session. | sandbox_transactions::receiver_incarnation_rules::confirmed_record
    async fn write_incarnation<S: ReceiverStore>(
        &self,
        store: &S,
        ctx: &OperationContext,
        proposed: &ReceiverIncarnation,
        write: IncarnationWrite<'_>,
    ) -> Result<ReceiverIncarnation, SandboxStoreError> {
        let status = S::persisted_status(ctx.lease.op_kind)?.as_str();
        let guard = incarnation_guard(status, ctx, proposed)?;
        let phase = ctx.lease.phase;
        let expected_epoch = context_epoch(ctx.owner_epoch)?;
        let attempt = self
            .run_phase_write(
                store,
                ctx,
                || store.measure(ctx.lease.op_kind, MeasuredPhase::Admission),
                |store, _, session| {
                    let change = ReceiverChange {
                        guard: guard.clone(),
                        phase,
                        proposed: proposed.clone(),
                        expected_epoch,
                        write: write.owned(),
                    };
                    Box::pin(store.core().stage_incarnation::<S>(session, change))
                },
            )
            .await?;
        match attempt {
            PhaseWrite::Known(known) => {
                let record = confirmed_record(known).ok_or(SandboxStoreError::Conflict)?;
                let receipt = incarnation_receipt(&guard, incarnation_field(phase), &record)?;
                let row = self
                    .sandboxes()
                    .find_one(receipt)
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(unavailable)?
                    .ok_or(SandboxStoreError::Conflict)?;
                validate_incarnation_row::<S>(&row, &record)?;
                Ok(record)
            }
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
                let result = async {
                    let receipt = incarnation_receipt(&guard, incarnation_field(phase), &applied)?;
                    let row = store
                        .read_operation_commit(&session, receipt, error)
                        .await?;
                    validate_incarnation_row::<S>(&row, &applied)?;
                    Ok(applied)
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    // formal: blocked — Read the held row, take the one step it allows and write only what it read. | MongoDB driver and async trait | Decided by sandbox_transactions::receiver_incarnation_rules::receiver_step. | receiver_incarnation::each_stored_record_allows_one_step
    async fn stage_incarnation<S: ReceiverStore>(
        &self,
        session: &mut ClientSession,
        change: ReceiverChange,
    ) -> Result<Confirmed<ReceiverIncarnation>, ApplyError> {
        let Some(row) = self
            .sandboxes()
            .find_one(change.guard.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        validate_incarnation_row::<S>(&row, &change.proposed).map_err(ApplyError::Domain)?;
        let current = read_epoch(&row).map_err(ApplyError::Domain)?;
        let field = incarnation_field(change.phase);
        let held = read_incarnation(&row, field).map_err(ApplyError::Domain)?;
        let step = staged_step(
            &row,
            held.as_ref(),
            &change.proposed,
            change.write.boot(),
            change.expected_epoch,
            current,
        )
        .map_err(ApplyError::Domain)?;
        let mut changes = Document::new();
        let record = match step {
            ReceiverStep::Superseded => return Ok(Confirmed::Superseded),
            ReceiverStep::Replay(record) => return Ok(Confirmed::Replayed(record.clone())),
            ReceiverStep::Reserve => {
                let reserved = reserved_epoch(
                    &row,
                    held.as_ref(),
                    change.phase,
                    &change.proposed.home_identity,
                    current,
                )
                .map_err(ApplyError::Domain)?;
                ReceiverIncarnation {
                    predecessor_epoch: current,
                    reserved_epoch: reserved,
                    ..change.proposed.clone()
                }
            }
            ReceiverStep::Bind((receiver, watermark)) => {
                let owner = change
                    .proposed
                    .select_owner(receiver, watermark)
                    .map_err(ApplyError::Domain)?;
                changes.insert("owner_epoch", owner.epoch as i64);
                changes.insert(CURRENT_OWNER, value(&owner).map_err(ApplyError::Domain)?);
                ReceiverIncarnation {
                    binding: Some(ReceiverBinding {
                        owner,
                        watermark: watermark.cloned(),
                    }),
                    ..change.proposed.clone()
                }
            }
        };
        changes.insert(field, value(&record).map_err(ApplyError::Domain)?);
        self.write_receiver(session, &row, change.guard, changes, record)
            .await
    }

    // formal: core — Confirm the record only when the exact row that was read has changed. | MongoDB driver | exact_field keeps all four receiver fields of that row. | worktrees::rules::cas_matched_one
    async fn write_receiver(
        &self,
        session: &mut ClientSession,
        row: &Document,
        guard: Document,
        changes: Document,
        record: ReceiverIncarnation,
    ) -> Result<Confirmed<ReceiverIncarnation>, ApplyError> {
        let mut guards = vec![guard];
        for name in ["owner_epoch", EXECUTING, ROLLBACK, CURRENT_OWNER] {
            guards.push(exact_field(row, name));
        }
        let mutation = self
            .sandboxes()
            .update_one(doc! {"$and": guards}, doc! {"$set": changes})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if cas_matched_one(mutation.matched_count) {
            Ok(Confirmed::Applied(record))
        } else {
            Ok(Confirmed::Superseded)
        }
    }
}

/// One receiver write with everything a retried transaction needs again.
struct ReceiverChange {
    guard: Document,
    phase: OpExecPhase,
    proposed: ReceiverIncarnation,
    expected_epoch: Option<i64>,
    write: OwnedIncarnationWrite,
}

/// A verified boot and the owner watermark that was read from it.
pub type VerifiedBoot<'a> = (&'a RuntimeIdentity, Option<&'a SandboxOwnerWatermark>);

// formal: core — Compare the stored record of this leg with the proposed write. | BSON equality of the stored owner | The owner is compared only when everything else agrees. | sandbox_transactions::receiver_incarnation_rules::receiver_step
pub fn staged_step<'a>(
    row: &Document,
    held: Option<&'a ReceiverIncarnation>,
    proposed: &ReceiverIncarnation,
    boot: Option<VerifiedBoot<'a>>,
    expected: Option<i64>,
    current: Option<i64>,
) -> Result<ReceiverStep<&'a ReceiverIncarnation, VerifiedBoot<'a>>, SandboxStoreError> {
    let runtime = boot.map(|(receiver, _)| receiver_runtime(receiver));
    receiver_step(
        held.map(|record| (record, record.claim())),
        &proposed.claim(),
        boot.zip(runtime.as_ref()),
        expected,
        current,
        |owner| Ok(row.get(CURRENT_OWNER) == Some(&value(owner)?)),
    )
}

// formal: core — Reserve above the row and both records of this Home. | BSON decoder | Only the record of the other leg is read here. | sandbox_transactions::receiver_incarnation_rules::next_reserved_epoch
fn reserved_epoch(
    row: &Document,
    held: Option<&ReceiverIncarnation>,
    phase: OpExecPhase,
    home: &str,
    current: Option<i64>,
) -> Result<Option<i64>, SandboxStoreError> {
    let other = read_incarnation(row, other_incarnation_field(phase))?;
    next_reserved_epoch(
        held.map(home_epoch),
        other.as_ref().map(home_epoch),
        home,
        current,
    )
    .map_err(|EpochExhausted| corrupt("Sandbox owner epoch is exhausted"))
}

// formal: core — Name the Home of a record and its highest epoch. | sandbox_storage::receiver_incarnation_readback::rules::receiver_record_highest_epoch
fn home_epoch(record: &ReceiverIncarnation) -> HomeEpoch<'_> {
    HomeEpoch {
        home_identity: &record.home_identity,
        highest: record.highest_epoch(),
    }
}

// formal: core — Expect no stored epoch without an owner and refuse an epoch outside the BSON range. | sandbox_transactions::receiver_incarnation_rules::expected_receiver_epoch
fn context_epoch(owner_epoch: u64) -> Result<Option<i64>, SandboxStoreError> {
    expected_receiver_epoch(owner_epoch)
        .map_err(|EpochOutOfRange| corrupt("Sandbox owner epoch exceeds the BSON integer range"))
}

// formal: core — Return the bound owner and refuse a record without a boot. | sandbox_transactions::receiver_incarnation_rules::receiver_receipt
fn bound_owner(record: ReceiverIncarnation) -> Result<SandboxTransportOwner, SandboxStoreError> {
    match receiver_receipt(record.binding, record.predecessor_epoch) {
        ReceiverReceipt::Bound(binding) => Ok(binding.owner),
        ReceiverReceipt::Reserved(_) => Err(corrupt("receiver incarnation has no boot binding")),
    }
}

/// The write of one leg, before its transaction starts.
#[derive(Clone, Copy)]
pub enum IncarnationWrite<'a> {
    Reserve,
    Bind(&'a RuntimeIdentity, Option<&'a SandboxOwnerWatermark>),
}

/// The same write, kept for every attempt of the transaction.
pub enum OwnedIncarnationWrite {
    Reserve,
    Bind(RuntimeIdentity, Option<Box<SandboxOwnerWatermark>>),
}

impl IncarnationWrite<'_> {
    // formal: blocked — Copy the write for one attempt of the transaction. | Wire types without a Verus declaration | No choice here. Each write keeps its kind. | receiver_incarnation::a_write_keeps_its_boot_and_watermark
    pub fn owned(self) -> OwnedIncarnationWrite {
        match self {
            Self::Reserve => OwnedIncarnationWrite::Reserve,
            Self::Bind(receiver, watermark) => {
                OwnedIncarnationWrite::Bind(receiver.clone(), watermark.cloned().map(Box::new))
            }
        }
    }
}

impl OwnedIncarnationWrite {
    // formal: blocked — Borrow the verified boot of a binding write. | Wire types without a Verus declaration | No choice here. The write itself names its boot. | receiver_incarnation::a_write_keeps_its_boot_and_watermark
    pub fn boot(&self) -> Option<VerifiedBoot<'_>> {
        match self {
            Self::Reserve => None,
            Self::Bind(receiver, watermark) => Some((receiver, watermark.as_deref())),
        }
    }
}

// formal: core — Admit the held operation, then let the row's own epoch be judged after the read. | BSON | epoch_guard finds the clause that only an owner epoch satisfies. | sandbox_transactions::receiver_incarnation_rules::reservation_admitted
pub fn incarnation_guard(
    status: &str,
    ctx: &OperationContext,
    proposed: &ReceiverIncarnation,
) -> Result<Document, SandboxStoreError> {
    let operation = ReceiverOperation {
        resource: &ctx.resource,
        operation_id: &ctx.lease.op_id,
        owner_member: &ctx.lease.owner_member,
        fence: ctx.lease.op_fence,
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        runtime_generation: ctx.runtime_generation,
    };
    if !reservation_admitted(&operation, &proposed.claim(), |home| {
        layer3_adapter::valid_home_identity(home)
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let mut filter = operation_phase_filter(status, ctx, ctx.lease.phase, true)?;
    filter.remove("owner_epoch");
    let guards = filter
        .get_document_mut("$expr")
        .map_err(corrupt)?
        .get_array_mut("$and")
        .map_err(corrupt)?;
    let clause =
        epoch_guard(guards).ok_or_else(|| corrupt("phase predicate lost its owner epoch guard"))?;
    guards.remove(clause);
    filter.insert("revision", proposed.revision);
    Ok(filter)
}

// formal: core — Find the first clause that tests the type of the owner epoch. | BSON | The clause is compared as a whole. | lifecycle_transaction::readback_rules::first_match
fn epoch_guard(guards: &[Bson]) -> Option<usize> {
    let epoch_type = Bson::Document(doc! {"$type": "$owner_epoch"});
    first_match(guards, &epoch_type, |guard, wanted| {
        guard
            .as_document()
            .and_then(|condition| condition.get_array("$in").ok())
            .and_then(|args| args.first())
            == Some(wanted)
    })
}

// formal: core — Refuse a row without an attached Home before its identity is computed. | Sandbox aggregate | row_keeps_reservation compares the Home that is attached. | sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver
fn validate_incarnation_row<S: ReceiverStore>(
    row: &Document,
    incarnation: &ReceiverIncarnation,
) -> Result<(), SandboxStoreError> {
    let sandbox = S::read_sandbox(row)?;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment());
    let matches = match_decoded_receiver(Ok::<_, SandboxStoreError>(home), |home| {
        let home_identity = home.identity().map_err(corrupt)?;
        Ok(row_keeps_reservation(&sandbox, &home_identity, incarnation))
    })?;
    matches.then_some(()).ok_or(SandboxStoreError::Conflict)
}

// formal: core — Keep the reserved Home, revision and any retained runtime of the row. | sandbox_storage::receiver_incarnation_readback::rules::receiver_row_matches_reservation
fn row_keeps_reservation(
    sandbox: &Sandbox,
    home_identity: &str,
    incarnation: &ReceiverIncarnation,
) -> bool {
    receiver_row_matches_reservation(
        &incarnation.home_identity,
        incarnation.revision,
        &incarnation.runtime_id,
        home_identity,
        sandbox.revision,
        sandbox
            .retained_runtime_binding()
            .map(|binding| binding.runtime_id.as_str()),
    )
}

// formal: core — Expect the bound owner, or the predecessor epoch of an open reservation. | BSON encoder | The guard and the written record are kept as they are. | sandbox_transactions::receiver_incarnation_rules::receiver_receipt
pub fn incarnation_receipt(
    guard: &Document,
    field: &'static str,
    incarnation: &ReceiverIncarnation,
) -> Result<Document, SandboxStoreError> {
    let mut filter = guard.clone();
    filter.insert(field, value(incarnation)?);
    match receiver_receipt(incarnation.binding.as_ref(), incarnation.predecessor_epoch) {
        ReceiverReceipt::Bound(binding) => {
            filter.insert("owner_epoch", binding.owner.epoch as i64);
            filter.insert(CURRENT_OWNER, value(&binding.owner)?);
        }
        ReceiverReceipt::Reserved(epoch) => {
            filter.insert("owner_epoch", epoch);
        }
    }
    Ok(filter)
}

// formal: core — Accept a stored record only as a valid reservation. | BSON decoder | A missing field is no record. validate_binding judges the bound boot. | sandbox_storage::receiver_incarnation_readback::rules::receiver_reservation_is_valid
pub fn read_incarnation(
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
        validate_binding(row, &incarnation, binding)?;
    }
    Ok(Some(incarnation))
}

// formal: core — Accept a stored binding only when it selects the same owner in its own row. | BSON Document | selected_sandbox compares the stored owner with the selected one. | sandbox_transactions::receiver_incarnation_rules::bound_row_matches
fn validate_binding(
    row: &Document,
    incarnation: &ReceiverIncarnation,
    binding: &ReceiverBinding,
) -> Result<(), SandboxStoreError> {
    let selected = incarnation.select_owner(&binding.owner.runtime, binding.watermark.as_ref())?;
    let matches = bound_row_matches(selected_sandbox(&binding.owner, &selected), || {
        row.get_str("_id").map_err(corrupt)
    })?;
    matches
        .then_some(())
        .ok_or_else(|| corrupt("invalid Sandbox receiver incarnation binding"))
}

// formal: core — Name the Sandbox of a stored owner that equals the selected one. | sandbox_storage::receiver_incarnation_readback::rules::receiver_bound_sandbox
fn selected_sandbox<'a>(
    stored: &'a SandboxTransportOwner,
    selected: &SandboxTransportOwner,
) -> Option<&'a str> {
    receiver_bound_sandbox(
        &receiver_owner_identity(stored),
        &receiver_owner_identity(selected),
    )
}

// formal: core — Read the owner epoch from either integer width and refuse every other value. | BSON | owner_epoch_field names the stored type. | sandbox_storage::receiver_incarnation_readback::rules::receiver_owner_epoch_from_field
pub fn read_epoch(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    receiver_owner_epoch_from_field(owner_epoch_field(row))
        .map_err(|()| corrupt("invalid BSON Sandbox owner epoch"))
}

// formal: blocked — Name the stored type of the owner epoch and keep its value. | BSON | Decided by sandbox_storage::receiver_incarnation_readback::rules::receiver_owner_epoch_from_field. | receiver_incarnation::every_stored_epoch_kind_is_named
pub fn owner_epoch_field(row: &Document) -> ReceiverOwnerEpochField {
    match row.get("owner_epoch") {
        None | Some(Bson::Null) => ReceiverOwnerEpochField::Absent,
        Some(Bson::Int32(value)) => ReceiverOwnerEpochField::Int32(*value),
        Some(Bson::Int64(value)) => ReceiverOwnerEpochField::Int64(*value),
        _ => ReceiverOwnerEpochField::Other,
    }
}

// formal: core — Keep the exact stored value of a field, or its absence. | BSON | The value is compared as a literal. | sandbox_transactions::receiver_incarnation_rules::field_guard
pub fn exact_field(row: &Document, field: &str) -> Document {
    match field_guard(row.get(field)) {
        FieldGuard::Exact(value) => {
            doc! {"$expr": {"$eq": [format!("${field}"), {"$literal": value}]}}
        }
        FieldGuard::Absent => doc! {field: {"$exists": false}},
    }
}

// formal: blocked — Keep the text of the original failure. | Display | No choice here. The text is passed on unchanged. | receiver_incarnation::a_selected_owner_keeps_each_refusal
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
