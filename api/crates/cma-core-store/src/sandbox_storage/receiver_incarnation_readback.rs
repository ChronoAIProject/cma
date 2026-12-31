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
    receiver_reservation_fields, ReceiverBound, ReceiverExpected, ReceiverOwnerIdentity,
    ReceiverRefreshAction, ReceiverRefreshLease, ReceiverRuntime,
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
    // formal: core — Refresh only the exact numbered lineage and target under the live majority filter. | MongoDB driver and retained decoders | receiver_refresh_required admits the kind, receiver_refresh_claim_action selects the binding read and match_decoded_receiver qualifies it. | sandbox_storage::receiver_incarnation_readback::rules::receiver_refresh_lease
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
        let lease = receiver_refresh_lease(&refresh_lease(previous), &refresh_lease(&current));
        let action = receiver_refresh_claim_action(
            lease,
            previous.owner_epoch,
            current.owner_epoch,
            || {
                // Match the stored lease exactly after substituting its observed expiry.
                let mut expected = previous.lease.clone();
                expected.lease_until_ms = current.lease.lease_until_ms;
                current.lease.renews(&expected)
            },
            || receiver_claim_context_matches(current.receiver_claim(), previous.receiver_claim()),
        );
        match action {
            ReceiverRefreshAction::Refuse => return Ok(None),
            ReceiverRefreshAction::UseCurrent => return Ok(Some(current)),
            ReceiverRefreshAction::ReadBinding => {}
        }
        let status = (decoders.persisted_status)(current.lease.op_kind)?.as_str();
        let filter = live_sandbox_phase_filter(status, &current)?;
        let row = self
            .sandboxes()
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()));
        let binding_matches = match_decoded_receiver(row, |row| {
            let phase = incarnation_field(current.lease.phase);
            match_decoded_receiver((decoders.incarnation)(&row, phase), |incarnation| {
                let record = (decoders.record)(&incarnation);
                match_decoded_receiver(Ok(record.owner), |owner| {
                    let handle = RuntimeHandle::new(record.runtime_id);
                    matches_bound_row(
                        &row,
                        &incarnation,
                        record,
                        &current,
                        &handle,
                        &owner.runtime,
                        decoders,
                    )
                })
            })
        })?;
        Ok(binding_matches.then_some(current))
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

    // formal: core — Read the bound receiver from the held phase's field only. | BSON Document and incarnation decoder | match_decoded_receiver refuses absence and preserves decode errors. | sandbox_storage::receiver_incarnation_readback::rules::incarnation_field
    pub fn bound_receiver_matches_row<I>(
        row: &Document,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
        decoders: &ReceiverReadbackDecoders<I>,
    ) -> Result<bool, SandboxStoreError> {
        let field = incarnation_field(ctx.lease.phase);
        match_decoded_receiver((decoders.incarnation)(row, field), |incarnation| {
            let record = (decoders.record)(&incarnation);
            matches_bound_row(row, &incarnation, record, ctx, handle, receiver, decoders)
        })
    }
}

// formal: no decision — Project the receiver-relevant lease lineage from the observed context.
fn refresh_lease(ctx: &OperationContext) -> ReceiverRefreshLease<'_> {
    ReceiverRefreshLease {
        operation_id: &ctx.lease.op_id,
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        fence: ctx.lease.op_fence,
        originating_fence: ctx.lease.originating_fence(),
        member: &ctx.lease.owner_member,
        deadline_at_ms: ctx.lease.deadline_at_ms,
    }
}

// formal: core — Validate the actual row and binding before comparing the stored BSON owner. | BSON Document and retained decoder | match_decoded_receiver, receiver_owner_read_plan and read_receiver_if_authorized keep the original refusals and conditional reads. | sandbox_storage::receiver_incarnation_readback::rules::receiver_binding_matches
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
        let bound_fence = unsigned_value(record.operation_fence).map_or_else(
            || u64::try_from(record.operation_fence).map_err(corrupt),
            Ok,
        )?;
        let matching_binding = receiver_binding_matches(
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
                fence: bound_fence,
                phase: record.phase,
                record_member: record.member,
                instance_id: &owner.instance_id,
                runtime_id: record.runtime_id,
            },
            &receiver_runtime(&owner.runtime),
            &receiver_runtime(receiver),
        );
        read_receiver_if_authorized(matching_binding, || {
            let observed_epoch = (decoders.owner_epoch)(row)?;
            let compare_owner =
                receiver_owner_read_plan(observed_epoch, owner.epoch, ctx.owner_epoch)
                    .map_err(|()| corrupt("Sandbox owner epoch exceeds the BSON integer range"))?;
            read_receiver_if_authorized(compare_owner, || {
                let stored_owner = row.get(CURRENT_OWNER);
                let expected_owner = bson::serialize_to_bson(owner).map_err(corrupt)?;
                Ok(stored_owner == Some(&expected_owner))
            })
        })
    })
}

// formal: no decision — Borrow every field of the stored Sandbox transport owner.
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

// formal: no decision — Borrow every field of the stored runtime identity.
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
// formal: core — Decode the executing reservation before rollback and fence past both records. | BSON Document and incarnation decoder | receiver_reservation_fields gives the field order and read_receiver_reservation_pair keeps the first decoder refusal. | sandbox_storage::receiver_incarnation_readback::rules::receiver_reservation_epoch
pub fn epoch_after_reservations<I>(
    row: &Document,
    proposed: u64,
    decoders: &ReceiverReadbackDecoders<I>,
) -> Result<u64, SandboxStoreError> {
    let [executing, rollback] = receiver_reservation_fields();
    let (executing, rollback) =
        read_receiver_reservation_pair((decoders.incarnation)(row, executing), || {
            (decoders.incarnation)(row, rollback)
        })?;
    receiver_reservation_epoch(
        proposed,
        executing.as_ref().and_then(decoders.highest_epoch),
        rollback.as_ref().and_then(decoders.highest_epoch),
    )
    .ok_or_else(|| corrupt("Sandbox receiver epoch is exhausted"))
}

// formal: no decision — Render the original failure as a corrupt store error.
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
