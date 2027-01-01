use serde::{Deserialize, Serialize};

use super::{BudgetError, BudgetPolicy};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_spec.rs");

/// Persisted with a real shared write in the same transaction as admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OwnerBudget {
    pub day: u64,
    pub spent: u64,
    pub reserved: u64,
    pub token_units: Option<[u64; 2]>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub day_timezone: Option<String>,
}

impl OwnerBudget {
    // formal: core — Resolve the accounting date with Jiff and apply advance_to_day. | budget::ledger::OwnerBudget::advance_to_day
    pub fn advance(&mut self, policy: &BudgetPolicy, now_seconds: u64) -> Result<(), BudgetError> {
        let day = policy.day(now_seconds)?;
        self.advance_to_day(&policy.day_timezone, day)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures advanced_owner_day_rule(old(self), final(self), zone, day, result)))]
    pub fn advance_to_day(&mut self, zone: &String, day: u64) -> Result<(), BudgetError> {
        let same_zone = match &self.day_timezone {
            Some(previous) => previous == zone,
            None => false,
        };
        if !same_zone {
            if self.spent != 0 || self.reserved != 0 {
                return Err(BudgetError::Unavailable);
            }
            self.day = day;
        }
        if day < self.day {
            return Err(BudgetError::Unavailable);
        }
        if day > self.day {
            self.day = day;
            self.spent = 0;
            // An unresolved turn never becomes free merely because a day ended.
        }
        self.day_timezone = Some(zone.clone());
        Ok(())
    }

    // formal: core — Read the turn allowance and adapt the Jiff accounting date through reserve_liability. | budget::ledger::OwnerBudget::reserve_liability
    pub fn reserve(&mut self, policy: &BudgetPolicy, now: u64) -> Result<(), BudgetError> {
        self.reserve_liability(policy, policy.turn_limit, now)
    }

    // formal: core — Validate the policy, resolve the Jiff accounting date and apply reserve_for_day. | budget::ledger::OwnerBudget::reserve_for_day
    pub fn reserve_liability(
        &mut self,
        policy: &BudgetPolicy,
        liability: u64,
        now: u64,
    ) -> Result<(), BudgetError> {
        policy.validate()?;
        let day = policy.day(now);
        self.reserve_for_day(policy, liability, day)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_hold_rule(old(self), final(self), policy, liability, day, result)))]
    pub fn reserve_for_day(
        &mut self,
        policy: &BudgetPolicy,
        liability: u64,
        day: Result<u64, BudgetError>,
    ) -> Result<(), BudgetError> {
        if liability == 0 {
            return Err(BudgetError::Unavailable);
        }
        let mut next = copy_owner_budget(self);
        next.advance_to_day(&policy.day_timezone, day?)?;
        let units = [policy.input_token_units, policy.output_token_units];
        if (next.spent != 0 || next.reserved != 0) && next.token_units != Some(units) {
            return Err(BudgetError::Unavailable);
        }
        let reserved = next
            .reserved
            .checked_add(liability)
            .ok_or(BudgetError::Unavailable)?;
        let total = next
            .spent
            .checked_add(reserved)
            .ok_or(BudgetError::OwnerExhausted)?;
        if total > policy.owner_day_limit {
            return Err(BudgetError::OwnerExhausted);
        }
        next.token_units = Some(units);
        next.reserved = reserved;
        *self = next;
        Ok(())
    }

    // formal: core — Resolve the reservation policy's Jiff accounting date and apply settle_for_day. | budget::ledger::OwnerBudget::settle_for_day
    pub fn settle(&mut self, reservation: &TurnReservation, now: u64) -> Result<(), BudgetError> {
        let day = reservation.policy.day(now)?;
        self.settle_for_day(reservation, day)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_settlement_rule(old(self), final(self), reservation, day, result)))]
    pub fn settle_for_day(
        &mut self,
        reservation: &TurnReservation,
        day: u64,
    ) -> Result<(), BudgetError> {
        let mut next = copy_owner_budget(self);
        next.advance_to_day(&reservation.policy.day_timezone, day)?;
        next.reserved = next
            .reserved
            .checked_sub(reservation.reserved_units)
            .ok_or(BudgetError::Unavailable)?;
        // Charge cross-day settlement to the current window conservatively.
        next.spent =
            crate::rules::bounded_add(next.spent, reservation.settlement_debit(), i64::MAX as u64)
                .ok_or(BudgetError::Unavailable)?;
        *self = next;
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_liability_rule(old(self), final(self), old(reservation), final(reservation), result)))]
    pub fn retain_observed_liability(
        &mut self,
        reservation: &mut TurnReservation,
    ) -> Result<(), BudgetError> {
        let required = reservation
            .observed
            .checked_add(reservation.policy.max_unobserved_units)
            .ok_or(BudgetError::Unavailable)?
            .max(reservation.reserved_units);
        let extra = required - reservation.reserved_units;
        let reserved = crate::rules::bounded_add(self.reserved, extra, i64::MAX as u64)
            .ok_or(BudgetError::Unavailable)?;
        self.reserved = reserved;
        reservation.reserved_units = required;
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures copied_owner_rule(previous, result)))]
pub fn copy_owner_budget(previous: &OwnerBudget) -> OwnerBudget {
    OwnerBudget {
        day: previous.day,
        spent: previous.spent,
        reserved: previous.reserved,
        token_units: previous.token_units,
        day_timezone: previous.day_timezone.as_ref().cloned(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct TurnReservation {
    pub policy: BudgetPolicy,
    pub reserved_units: u64,
    pub observed: u64,
    pub last_usage_at: u64,
    pub final_usage_known: bool,
    /// Certified final runtime request count, supplied with authoritative settlement.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub final_model_calls: Option<u64>,
    pub stop: Option<BudgetError>,
    pub settled: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl TurnReservation {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_turn_rule(policy, now, result)))]
    pub fn new(policy: BudgetPolicy, now: u64) -> Self {
        Self {
            reserved_units: policy.turn_limit,
            policy,
            observed: 0,
            last_usage_at: now,
            final_usage_known: false,
            final_model_calls: None,
            stop: None,
            settled: false,
        }
    }

    /// What settlement debits. Missing final usage retains the full allowance,
    /// never an assumed zero.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_debit_rule(self, result)))]
    pub fn settlement_debit(&self) -> u64 {
        if self.final_usage_known {
            self.observed
        } else {
            self.observed.max(self.reserved_units)
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_rule(old(self), final(self), input, output, now, result)))]
    pub fn observe(&mut self, input: u64, output: u64, now: u64) -> Result<(), BudgetError> {
        let units = self.policy.value_usage(input, output)?;
        if units < self.observed || now < self.last_usage_at || self.settled {
            return Err(BudgetError::Unavailable);
        }
        self.observed = units;
        self.last_usage_at = now;
        if self.stop.is_none() {
            if let Err(reason) = self.policy.require_turn_headroom(units) {
                self.stop = Some(reason);
            }
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revalidated_turn_rule(old(self), final(self), policy, result)))]
    pub fn revalidate_limits(&mut self, policy: &BudgetPolicy) -> Result<(), BudgetError> {
        if self.policy.input_token_units != policy.input_token_units
            || self.policy.output_token_units != policy.output_token_units
            || self.policy.day_timezone != policy.day_timezone
        {
            return Err(BudgetError::Unavailable);
        }
        tighten_turn_policy(&mut self.policy, policy, self.observed)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_reason_rule(self, now, result)))]
    pub fn stop_reason(&self, now: u64) -> Option<BudgetError> {
        if let Some(reason) = self.stop {
            return Some(reason);
        }
        match now.checked_sub(self.last_usage_at) {
            Some(age) if age <= self.policy.usage_timeout_seconds => None,
            _ => Some(BudgetError::Unavailable),
        }
    }
}

impl TurnReservation {
    /// A lower live limit takes effect without releasing outstanding liability.
    /// Changing valuation cannot reinterpret reservations already made.
    // formal: core — Validate the Jiff timezone before applying the verified valuation and live limits. | budget::ledger::TurnReservation::revalidate_limits
    pub fn revalidate(&mut self, policy: &BudgetPolicy) -> Result<(), BudgetError> {
        policy.validate()?;
        self.revalidate_limits(policy)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tightened_turn_rule(old(current), final(current), new_policy, observed, result)))]
pub fn tighten_turn_policy(
    current: &mut BudgetPolicy,
    new_policy: &BudgetPolicy,
    observed: u64,
) -> Result<(), BudgetError> {
    current.turn_limit = current.turn_limit.min(new_policy.turn_limit);
    current.max_calls_per_turn = current
        .max_calls_per_turn
        .min(new_policy.max_calls_per_turn);
    current.max_unobserved_units = current
        .max_unobserved_units
        .max(new_policy.max_unobserved_units);
    current.usage_timeout_seconds = current
        .usage_timeout_seconds
        .min(new_policy.usage_timeout_seconds);
    current.require_turn_headroom(observed)
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OwnerBudget { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OwnerBudget { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for TurnReservation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for TurnReservation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
