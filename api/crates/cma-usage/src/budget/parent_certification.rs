//! Budget rules for a closed main execution. The adapter owns authentication
//! and proof that every attempt is accounted for. The store owns durable fences.

use std::num::{NonZeroU32, NonZeroU64};

use super::{BudgetError, OwnerBudget, TurnReservation};
use cma_types::{AgentId, SubjectId};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parent_certification_spec.rs");

#[cfg(test)]
mod tests;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentExecution {
    pub owner: SubjectId,
    pub agent: AgentId,
    pub turn_sequence: NonZeroU64,
    pub runtime_generation: NonZeroU64,
    pub execution_id: String,
    pub producer: String,
    pub protocol_version: NonZeroU32,
}

/// Structurally valid receipt data does not establish a trusted producer.
pub struct MainExecutionReceipt {
    pub execution: ParentExecution,
    pub id: String,
    pub digest: [u8; 32],
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub model_calls: u64,
}

pub enum ExecutionClose {
    Unresolved,
    MainExecution(MainExecutionReceipt),
    AuxiliaryExecution,
}

/// Implement only at the trusted adapter boundary. The adapter verifies the
/// producer, protocol, execution scope and completeness before returning a receipt.
pub trait ParentCloseVerifier {
    type Proof: ?Sized;

    fn verify(
        &self,
        expected: &ParentExecution,
        proof: &Self::Proof,
    ) -> Result<ExecutionClose, BudgetError>;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReceiptBinding {
    pub execution: ParentExecution,
    pub id: String,
    pub digest: [u8; 32],
}

/// Both bindings must come from the same snapshot as the parent. The producer
/// slot is keyed by producer and receipt ID, independently of the parent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct ReceiptSlots<'a> {
    pub parent: Option<&'a ReceiptBinding>,
    pub producer: Option<&'a ReceiptBinding>,
}

pub struct VerifiedParentClose {
    binding: ReceiptBinding,
    input_tokens: u64,
    output_tokens: u64,
    model_calls: u64,
}

impl VerifiedParentClose {
    pub fn verify<V: ParentCloseVerifier>(
        verifier: &V,
        expected: &ParentExecution,
        proof: &V::Proof,
    ) -> Result<Option<Self>, BudgetError> {
        let receipt = match verifier.verify(expected, proof)? {
            ExecutionClose::Unresolved => return Ok(None),
            ExecutionClose::AuxiliaryExecution => return Err(BudgetError::Unavailable),
            ExecutionClose::MainExecution(receipt) => receipt,
        };
        let valid_id = |id: &str| {
            !id.is_empty()
                && id.len() <= 256
                && id.trim() == id
                && !id.chars().any(char::is_control)
        };
        if !same_parent_execution(&receipt.execution, expected)
            || !valid_id(&expected.execution_id)
            || !valid_id(&expected.producer)
            || !valid_id(&receipt.id)
            || i64::try_from(receipt.model_calls).is_err()
        {
            return Err(BudgetError::Unavailable);
        }
        Ok(Some(Self {
            binding: ReceiptBinding {
                execution: receipt.execution,
                id: receipt.id,
                digest: receipt.digest,
            },
            input_tokens: receipt.input_tokens,
            output_tokens: receipt.output_tokens,
            model_calls: receipt.model_calls,
        }))
    }

    pub fn binding(&self) -> &ReceiptBinding {
        &self.binding
    }

    pub fn plan(
        &self,
        parent: &ParentExecution,
        slots: ReceiptSlots<'_>,
        reservation: &TurnReservation,
        booking: Option<(&OriginalParentDebit, &OwnerBudget)>,
    ) -> Result<SettlementPlan, BudgetError> {
        if let ReceiptAction::ReadExisting = receipt_action(&self.binding, parent, &slots)? {
            return Ok(SettlementPlan::ReadExisting);
        }
        if reservation.final_usage_known
            || reservation.final_model_calls.is_some()
            || reservation.settled != booking.is_some()
        {
            return Err(BudgetError::Unavailable);
        }
        let final_units = reservation
            .policy
            .value_usage(self.input_tokens, self.output_tokens)?;
        let retained_units = pending_liability(reservation, final_units)?;
        let Some((original, owner)) = booking else {
            return Ok(SettlementPlan::PendingTerminal { retained_units });
        };
        let owner_day = original.owner_day;
        if original.booked_at < reservation.last_usage_at
            || reservation.policy.day(original.booked_at)? != owner_day
            || original.units < reservation.observed
            || owner.day < owner_day
            || owner.day_timezone.as_deref() != Some(reservation.policy.day_timezone.as_str())
        {
            return Err(BudgetError::Unavailable);
        }
        let delta = debit_correction(final_units, original.units)?;
        let owner_spent = if owner.day > owner_day {
            None
        } else {
            let valuation = [
                reservation.policy.input_token_units,
                reservation.policy.output_token_units,
            ];
            if owner.token_units != Some(valuation) || owner.spent < original.units {
                return Err(BudgetError::Unavailable);
            }
            Some(
                owner
                    .spent
                    .checked_add_signed(delta)
                    .filter(|spent| i64::try_from(*spent).is_ok())
                    .ok_or(BudgetError::Unavailable)?,
            )
        };
        Ok(SettlementPlan::CorrectBooked {
            final_units,
            model_calls: self.model_calls,
            delta,
            owner_day,
            owner_spent,
            platform: original.platform,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    parent_identity_rule(left, right, result),
))]
fn same_parent_execution(left: &ParentExecution, right: &ParentExecution) -> bool {
    left.owner.0.as_str() == right.owner.0.as_str()
        && left.agent.0.as_str() == right.agent.0.as_str()
        && left.turn_sequence.get() == right.turn_sequence.get()
        && left.runtime_generation.get() == right.runtime_generation.get()
        && left.execution_id.as_str() == right.execution_id.as_str()
        && left.producer.as_str() == right.producer.as_str()
        && left.protocol_version.get() == right.protocol_version.get()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    receipt_binding_rule(left, right, result),
))]
fn same_receipt_binding(left: &ReceiptBinding, right: &ReceiptBinding) -> bool {
    if !same_parent_execution(&left.execution, &right.execution)
        || left.id.as_str() != right.id.as_str()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 32,
            parent_identity_matches(&left.execution, &right.execution),
            left.id@ == right.id@,
            forall |i: int| 0 <= i < index ==> #[trigger] left.digest@[i] == right.digest@[i],
        decreases 32 - index
    ))]
    while index < 32 {
        if left.digest[index] != right.digest[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(left.digest@[index as int] != right.digest@[index as int]);
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(left.digest@ =~= right.digest@);
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
enum ReceiptAction {
    Apply,
    ReadExisting,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    receipt_action_rule(binding, parent, slots, result),
))]
fn receipt_action(
    binding: &ReceiptBinding,
    parent: &ParentExecution,
    slots: &ReceiptSlots<'_>,
) -> Result<ReceiptAction, BudgetError> {
    if !same_parent_execution(&binding.execution, parent) {
        return Err(BudgetError::Unavailable);
    }
    match (slots.parent, slots.producer) {
        (None, None) => Ok(ReceiptAction::Apply),
        (Some(parent), Some(producer))
            if same_receipt_binding(parent, binding) && same_receipt_binding(producer, parent) =>
        {
            Ok(ReceiptAction::ReadExisting)
        }
        _ => Err(BudgetError::Unavailable),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookedPlatformPeriod {
    pub start: u64,
    pub shard: Option<u16>,
}

pub struct OriginalParentDebit {
    pub booked_at: u64,
    pub owner_day: u64,
    pub units: u64,
    pub platform: Option<BookedPlatformPeriod>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SettlementPlan {
    ReadExisting,
    PendingTerminal {
        retained_units: u64,
    },
    CorrectBooked {
        final_units: u64,
        model_calls: u64,
        delta: i64,
        owner_day: u64,
        /// Absent when the original owner window has rolled over.
        owner_spent: Option<u64>,
        platform: Option<BookedPlatformPeriod>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pending_liability_rule(reservation, final_units, result)
))]
pub fn pending_liability(
    reservation: &TurnReservation,
    final_units: u64,
) -> Result<u64, BudgetError> {
    let retained = reservation.reserved_units.max(final_units);
    if final_units < reservation.observed || retained > i64::MAX as u64 {
        return Err(BudgetError::Unavailable);
    }
    Ok(retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures debit_correction_rule(final_units, original_debit, result)
))]
pub fn debit_correction(final_units: u64, original_debit: u64) -> Result<i64, BudgetError> {
    if final_units > i64::MAX as u64 || original_debit > i64::MAX as u64 {
        return Err(BudgetError::Unavailable);
    }
    Ok(final_units as i64 - original_debit as i64)
}

pub enum AuxiliaryParentState {
    AwaitingCertificate,
    Applied,
    Ineligible,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AuxiliaryReadiness {
    Wait,
    RecheckPassed,
}

/// Use only for enrolled work. The caller supplies the existing task expiry
/// and rechecks ownership, generation, custody and current policy at recovery.
/// Passing these checks still requires the ordinary budget admission.
pub fn auxiliary_readiness(
    parent: AuxiliaryParentState,
    hold_or_dispatch_possible: bool,
    now: u64,
    expires_at: u64,
    revalidate: impl FnOnce() -> Result<(), BudgetError>,
) -> Result<AuxiliaryReadiness, BudgetError> {
    if hold_or_dispatch_possible || now >= expires_at {
        return Err(BudgetError::Unavailable);
    }
    match parent {
        AuxiliaryParentState::AwaitingCertificate => Ok(AuxiliaryReadiness::Wait),
        AuxiliaryParentState::Applied => {
            revalidate()?;
            Ok(AuxiliaryReadiness::RecheckPassed)
        }
        AuxiliaryParentState::Ineligible => Err(BudgetError::Unavailable),
    }
}
