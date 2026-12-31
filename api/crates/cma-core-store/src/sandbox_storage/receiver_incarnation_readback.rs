//! Read back the reserved or bound Sandbox receiver on the held operation.

use super::operation_readback::live_sandbox_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::integer::unsigned_value;
use cma_operation_runner::{
    fenced_timeout::OperationContext, receiver::receiver_claim_context_matches,
};
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus},
    SandboxStoreError,
};
use layer3_adapter::{
    owner_protocol::SandboxTransportOwner, wire::v4::RuntimeIdentity, RuntimeHandle,
};
use mongodb::{
    bson::{self, Document},
    options::ReadConcern,
};

pub mod rules;
pub use rules::{incarnation_field, EXECUTING, ROLLBACK};
use rules::{
    match_decoded_receiver, read_receiver_if_authorized, read_receiver_reservation_pair,
    receiver_binding_matches, receiver_owner_read_plan, receiver_refresh_claim_action,
    receiver_refresh_lease, receiver_refresh_required, receiver_reservation_epoch,
    receiver_reservation_fields, refresh_lease, ReceiverBound, ReceiverExpected,
    ReceiverOwnerIdentity, ReceiverRefreshAction, ReceiverRefreshLeaseMatch, ReceiverRuntime,
};

pub const CURRENT_OWNER: &str = "sandbox_receiver_owner";

pub struct ReceiverReadbackDecoders<I> {
    pub incarnation: fn(&Document, &str) -> Result<Option<I>, SandboxStoreError>,
    pub validate_row: fn(&Document, &I) -> Result<(), SandboxStoreError>,
    pub record: fn(&I) -> ReceiverReadbackRecord<'_>,
    pub highest_epoch: fn(&I) -> Option<i64>,
    pub owner_epoch: fn(&Document) -> Result<Option<i64>, SandboxStoreError>,
    pub persisted_status: fn(MajorOpKind) -> Result<SandboxStatus, SandboxStoreError>,
}

pub struct ReceiverReadbackRecord<'a> {
    pub operation_id: &'a str,
    pub operation_fence: i64,
    pub phase: OpExecPhase,
    pub member: &'a str,
    pub runtime_id: &'a str,
    pub owner: Option<&'a SandboxTransportOwner>,
}

impl CoreStore {
    // formal: core — Refresh only a Revive or image update and return any other context unchanged. | MongoDB driver and retained decoders | refresh_action judges the current operation and refreshed_binding_matches the stored receiver. | sandbox_storage::receiver_incarnation_readback::rules::receiver_refresh_required
    pub async fn refresh_incarnation_context<I>(
        &self,
        previous: &OperationContext,
        decoders: &ReceiverReadbackDecoders<I>,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !receiver_refresh_required(previous.lease.op_kind) {
            return Ok(Some(previous.clone()));
        }
        let shard = layer2_core::sandbox_shard_id(previous.sandbox_id.as_str());
        let Some(current) = self
            .read_admitted_sandbox_operation(
                &previous.sandbox_id,
                shard,
                decoders.owner_epoch,
                decoders.persisted_status,
            )
            .await?
        else {
            return Ok(None);
        };
        match refresh_action(previous, &current) {
            ReceiverRefreshAction::Refuse => return Ok(None),
            ReceiverRefreshAction::UseCurrent => return Ok(Some(current)),
            ReceiverRefreshAction::ReadBinding => {}
        }
        let binding_matches = self.refreshed_binding_matches(&current, decoders).await?;
        Ok(binding_matches.then_some(current))
    }

    // formal: core — Compare the receiver bound under the current operation with its own stored runtime. | MongoDB find_one | The phase plan selects the row and held_incarnation its field. matches_bound_row judges the present owner. | sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver
    async fn refreshed_binding_matches<I>(
        &self,
        current: &OperationContext,
        decoders: &ReceiverReadbackDecoders<I>,
    ) -> Result<bool, SandboxStoreError> {
        let status = (decoders.persisted_status)(current.lease.op_kind)?.as_str();
        let filter = live_sandbox_phase_filter(status, current)?;
        let row = self
            .sandboxes()
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()));
        match_decoded_receiver(row, |row| {
            match_decoded_receiver(
                held_incarnation(&row, current.lease.phase, decoders),
                |incarnation| {
                    let record = (decoders.record)(&incarnation);
                    match_decoded_receiver(Ok(record.owner), |owner| {
                        let handle = RuntimeHandle::new(record.runtime_id);
                        matches_bound_row(
                            &row,
                            &incarnation,
                            record,
                            current,
                            &handle,
                            &owner.runtime,
                            decoders,
                        )
                    })
                },
            )
        })
    }

    /// A dispatch or existing provider boot alone cannot authorize the
    /// receiver. Reload the exact bound owner under the live operation fence.
    // formal: core — Validate the bound owner from the live majority row only. | MongoDB find_one | The phase plan selects the row. The original result passes to the absent, error or present gate. | sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver
    pub async fn bound_receiver_matches<I>(
        &self,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
        decoders: &ReceiverReadbackDecoders<I>,
    ) -> Result<bool, SandboxStoreError> {
        let status = (decoders.persisted_status)(ctx.lease.op_kind)?.as_str();
        let filter = live_sandbox_phase_filter(status, ctx)?;
        let row = self
            .sandboxes()
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()));
        match_decoded_receiver(row, |row| {
            Self::bound_receiver_matches_row(&row, ctx, handle, receiver, decoders)
        })
    }

    // formal: core — Refuse an absent receiver, keep a decode error and judge the present one. | BSON Document and incarnation decoder | held_incarnation reads the field and matches_bound_row judges the record. | sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver
    pub fn bound_receiver_matches_row<I>(
        row: &Document,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
        decoders: &ReceiverReadbackDecoders<I>,
    ) -> Result<bool, SandboxStoreError> {
        match_decoded_receiver(
            held_incarnation(row, ctx.lease.phase, decoders),
            |incarnation| {
                let record = (decoders.record)(&incarnation);
                matches_bound_row(row, &incarnation, record, ctx, handle, receiver, decoders)
            },
        )
    }
}

// formal: core — Read the receiver only from the field of the held phase. | BSON Document and incarnation decoder | The decoder error is passed on unchanged. | sandbox_storage::receiver_incarnation_readback::rules::incarnation_field
fn held_incarnation<I>(
    row: &Document,
    phase: OpExecPhase,
    decoders: &ReceiverReadbackDecoders<I>,
) -> Result<Option<I>, SandboxStoreError> {
    let field = incarnation_field(phase);
    (decoders.incarnation)(row, field)
}

// formal: core — Refuse another lineage, use the current claim or read the stored binding. | Runner OperationContext | refreshed_lineage compares both leases. | sandbox_storage::receiver_incarnation_readback::rules::receiver_refresh_claim_action
fn refresh_action(
    previous: &OperationContext,
    current: &OperationContext,
) -> ReceiverRefreshAction {
    receiver_refresh_claim_action(
        refreshed_lineage(previous, current),
        previous.owner_epoch,
        current.owner_epoch,
        || {
            // Match the stored lease exactly after substituting its observed expiry.
            let mut expected = previous.lease.clone();
            expected.lease_until_ms = current.lease.lease_until_ms;
            current.lease.renews(&expected)
        },
        || receiver_claim_context_matches(current.receiver_claim(), previous.receiver_claim()),
    )
}

// formal: core — Compare the exact lineage of both leases. | sandbox_storage::receiver_incarnation_readback::rules::receiver_refresh_lease
fn refreshed_lineage(
    previous: &OperationContext,
    current: &OperationContext,
) -> ReceiverRefreshLeaseMatch {
    receiver_refresh_lease(
        &refresh_lease(previous.lease.observe()),
        &refresh_lease(current.lease.observe()),
    )
}

// formal: core — Validate the actual row before its owner is read and refuse an absent owner. | BSON Document and retained decoder | bound_owner_matches judges the present owner. | sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver
fn matches_bound_row<I>(
    row: &Document,
    incarnation: &I,
    record: ReceiverReadbackRecord<'_>,
    ctx: &OperationContext,
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
    decoders: &ReceiverReadbackDecoders<I>,
) -> Result<bool, SandboxStoreError> {
    let observed_owner = (decoders.validate_row)(row, incarnation).map(|()| record.owner);
    match_decoded_receiver(observed_owner, |owner| {
        let matching_binding = binding_matches(owner, &record, ctx, handle, receiver)?;
        bound_owner_matches(matching_binding, row, owner, ctx, decoders.owner_epoch)
    })
}

// formal: core — Compare the recorded operation and runtime with the held operation. | String borrows | bound_fence refuses a negative fence first. | sandbox_storage::receiver_incarnation_readback::rules::receiver_binding_matches
fn binding_matches(
    owner: &SandboxTransportOwner,
    record: &ReceiverReadbackRecord<'_>,
    ctx: &OperationContext,
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
) -> Result<bool, SandboxStoreError> {
    let fence = bound_fence(record.operation_fence)?;
    Ok(receiver_binding_matches(
        &ReceiverExpected {
            operation_id: &ctx.lease.op_id,
            current_fence: ctx.lease.op_fence,
            originating_fence: ctx.lease.originating_fence(),
            phase: ctx.lease.phase,
            kind: ctx.lease.op_kind,
            owner_member: &ctx.lease.owner_member,
            runtime_id: handle.as_str(),
            runtime_generation: ctx.runtime_generation,
        },
        &ReceiverBound {
            operation_id: record.operation_id,
            fence,
            phase: record.phase,
            record_member: record.member,
            instance_id: &owner.instance_id,
            runtime_id: record.runtime_id,
        },
        &receiver_runtime(&owner.runtime),
        &receiver_runtime(receiver),
    ))
}

// formal: blocked — Read the recorded fence as unsigned and keep the standard conversion error. | Standard integer conversion error | Decided by cma_kit_mongo::integer::unsigned_value. | receiver_incarnation_readback::a_negative_recorded_fence_keeps_the_standard_error
fn bound_fence(fence: i64) -> Result<u64, SandboxStoreError> {
    unsigned_value(fence).map_or_else(|| u64::try_from(fence).map_err(corrupt), Ok)
}

// formal: core — Read the installed owner only for a matching binding. | BSON Document and retained decoder | stored_owner_matches judges the installed owner. | sandbox_storage::receiver_incarnation_readback::rules::read_receiver_if_authorized
fn bound_owner_matches(
    matching_binding: bool,
    row: &Document,
    owner: &SandboxTransportOwner,
    ctx: &OperationContext,
    read_epoch: fn(&Document) -> Result<Option<i64>, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    read_receiver_if_authorized(matching_binding, || {
        stored_owner_matches(row, owner, ctx.owner_epoch, read_epoch)
    })
}

// formal: core — Compare the complete stored owner only when all three epochs agree. | BSON encoding and equality | owner_epochs_match judges the epochs before the owner is encoded. | sandbox_storage::receiver_incarnation_readback::rules::read_receiver_if_authorized
fn stored_owner_matches(
    row: &Document,
    owner: &SandboxTransportOwner,
    expected_epoch: u64,
    read_epoch: fn(&Document) -> Result<Option<i64>, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    let compare_owner = owner_epochs_match(read_epoch(row)?, owner.epoch, expected_epoch)?;
    read_receiver_if_authorized(compare_owner, || {
        let stored_owner = row.get(CURRENT_OWNER);
        let expected_owner = bson::serialize_to_bson(owner).map_err(corrupt)?;
        Ok(stored_owner == Some(&expected_owner))
    })
}

// formal: core — Refuse a bound epoch outside the BSON range before comparing it. | sandbox_storage::receiver_incarnation_readback::rules::receiver_owner_read_plan
fn owner_epochs_match(
    observed: Option<i64>,
    bound: u64,
    expected: u64,
) -> Result<bool, SandboxStoreError> {
    receiver_owner_read_plan(observed, bound, expected)
        .map_err(|()| corrupt("Sandbox owner epoch exceeds the BSON integer range"))
}

// formal: blocked — Borrow every field of the stored Sandbox transport owner. | Wire types without a Verus declaration | No choice here. The complete pattern names each field once. | receiver_incarnation_readback::an_owner_is_compared_with_every_stored_field
pub fn receiver_owner_identity(owner: &SandboxTransportOwner) -> ReceiverOwnerIdentity<'_> {
    let SandboxTransportOwner {
        protocol,
        runtime,
        instance_id,
        epoch,
    } = owner;
    ReceiverOwnerIdentity {
        protocol: *protocol,
        instance_id,
        epoch: *epoch,
        runtime: receiver_runtime(runtime),
    }
}

// formal: blocked — Borrow every field of the stored runtime identity. | Wire types without a Verus declaration | No choice here. The complete pattern names each field once. | receiver_incarnation_readback::an_owner_is_compared_with_every_stored_field
pub(crate) fn receiver_runtime(runtime: &RuntimeIdentity) -> ReceiverRuntime<'_> {
    let RuntimeIdentity {
        sandbox_id,
        generation,
        home_identity,
        boot_id,
    } = runtime;
    ReceiverRuntime {
        sandbox_id,
        generation: *generation,
        home_identity,
        boot_id,
    }
}

/// The claim transaction must fence unbound reservations as well as the
/// installed owner. Both image update legs remain visible during takeover.
// formal: core — Fence past both reserved receivers and refuse an exhausted epoch. | BSON Document and incarnation decoder | reserved_receivers reads both records first. | sandbox_storage::receiver_incarnation_readback::rules::receiver_reservation_epoch
pub fn epoch_after_reservations<I>(
    row: &Document,
    proposed: u64,
    decoders: &ReceiverReadbackDecoders<I>,
) -> Result<u64, SandboxStoreError> {
    let (executing, rollback) = reserved_receivers(row, decoders)?;
    receiver_reservation_epoch(
        proposed,
        executing.as_ref().and_then(decoders.highest_epoch),
        rollback.as_ref().and_then(decoders.highest_epoch),
    )
    .ok_or_else(|| corrupt("Sandbox receiver epoch is exhausted"))
}

// formal: core — Decode the executing reservation before rollback and keep the first refusal. | BSON Document and incarnation decoder | receiver_reservation_fields names both fields. | sandbox_storage::receiver_incarnation_readback::rules::read_receiver_reservation_pair
fn reserved_receivers<I>(
    row: &Document,
    decoders: &ReceiverReadbackDecoders<I>,
) -> Result<(Option<I>, Option<I>), SandboxStoreError> {
    let [executing, rollback] = receiver_reservation_fields();
    read_receiver_reservation_pair((decoders.incarnation)(row, executing), || {
        (decoders.incarnation)(row, rollback)
    })
}

// formal: blocked — Render the original failure as a corrupt store error. | Display | No choice here. The text is passed on unchanged. | receiver_incarnation_readback::reservation_readback_checks_both_rows_before_advancing_the_epoch
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
