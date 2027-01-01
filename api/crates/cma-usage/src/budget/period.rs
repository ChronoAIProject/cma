//! One platform spend period: model liability mirrored from owner rows, the
//! latest cloud observation and the typed closures that form the platform
//! admission state. Pure accounting; persistence and transactions live below.

use serde::{Deserialize, Serialize};

use crate::rules;

use super::{BudgetError, PlatformBudgetPolicy, SpendLevels};
use super::{OperatorAdmissionState, PlatformAdmissionState};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("period_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SAFE_TOTAL: u64 = i64::MAX as u64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ClosureReason {
    /// committed ≥ warning level: new registrations are refused.
    SpendWarning,
    /// committed ≥ disposable: new commitments are refused and running work stops.
    SpendStop,
    /// A required source is stale, missing or inconsistent: new commitments are refused.
    MeteringUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Closure {
    pub reason: ClosureReason,
    pub since: u64,
    /// Settings revision under which the closure was entered.
    pub settings_revision: u64,
    /// Evidence only; never authority.
    pub committed_at_entry: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CloudObservation {
    pub observed_through: u64,
    pub units: u64,
    pub recorded_at: u64,
    pub settings_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PlatformPeriodLedger {
    pub period_start: u64,
    pub period_end: u64,
    /// Revision the levels were last computed under.
    pub settings_revision: u64,
    pub spent: u64,
    pub reserved: u64,
    pub adjustments: u64,
    /// Latest observation; history lives in separate observation records.
    pub cloud: Option<CloudObservation>,
    pub closures: Vec<Closure>,
    pub evaluated_at: u64,
    /// Row compare-and-swap counter, incremented by every persisting writer.
    pub revision: u64,
}

/// A refused admission leaves the ledger untouched. `closures` are what the
/// caller enters outside its aborted transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: BudgetError,
    pub closures: Vec<Closure>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evaluation {
    pub entered: Vec<Closure>,
    pub lifted: Vec<ClosureReason>,
}

impl Evaluation {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evaluation_changed_rule(self, result)))]
    pub fn changed(&self) -> bool {
        !self.entered.is_empty() || !self.lifted.is_empty()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PlatformPeriodLedger {
    /// Read decisions cannot depend on an evaluator successfully persisting its
    /// latest result. Derive new closures from current evidence, but leave lifts
    /// to the authoritative evaluator so a read never reopens a persisted stop.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_preview_rule(self, policy, settings_revision, now, result), result.is_ok()))]
    pub fn admission_state(
        &self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        now: u64,
    ) -> Result<PlatformAdmissionState, BudgetError> {
        let mut evaluated = copy_period(self);
        let mut evaluation = evaluated.evaluate(policy, settings_revision, now)?;
        let mut closures = copy_closures(&self.closures);
        closures.append(&mut evaluation.entered);
        Ok(PlatformAdmissionState {
            configured: true,
            closures,
            operator_control: OperatorAdmissionState::Open,
        })
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opened_period_rule(policy, settings_revision, result)))]
    pub fn open(
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
    ) -> Result<Self, BudgetError> {
        let (period_start, period_end) = policy.period_bounds()?;
        Ok(Self {
            period_start,
            period_end,
            settings_revision,
            spent: 0,
            reserved: 0,
            adjustments: 0,
            cloud: None,
            closures: Vec::new(),
            evaluated_at: 0,
            revision: 0,
        })
    }

    /// Latest observed cloud units plus a rounded-up linear projection to `now`.
    /// An unconfigured, missing, future or stale source is unavailable, never zero.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_committed_rule(self, policy, now, result)))]
    pub fn cloud_committed(
        &self,
        policy: &PlatformBudgetPolicy,
        now: u64,
    ) -> Result<u64, BudgetError> {
        let cloud = policy.cloud.as_ref().ok_or(BudgetError::Unavailable)?;
        let observed = self.cloud.as_ref().ok_or(BudgetError::Unavailable)?;
        rules::cloud_commitment(
            now,
            observed.observed_through,
            cloud.max_observation_age_seconds,
            observed.units,
            cloud.run_rate_units_per_day,
        )
        .ok_or(BudgetError::Unavailable)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures committed_rule(self, policy, now, result)))]
    pub fn committed(&self, policy: &PlatformBudgetPolicy, now: u64) -> Result<u64, BudgetError> {
        let cloud = self.cloud_committed(policy, now)?;
        rules::spend_total(self.spent, self.reserved, cloud, self.adjustments)
            .ok_or(BudgetError::Unavailable)
    }

    /// Admit an already-valued liability and enter any new warning. A refusal
    /// leaves the ledger unchanged and returns the closures for the caller.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_rule(old(self), final(self), policy, settings_revision, liability, now, result)))]
    pub fn reserve_commitment(
        &mut self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        liability: u64,
        now: u64,
    ) -> Result<Vec<Closure>, Refusal> {
        match plan_admission(self, policy, liability, now) {
            AdmissionPlan::Approve {
                period_end,
                total,
                warn,
            } => Ok(apply_admission(
                self,
                period_end,
                liability,
                settings_revision,
                now,
                total,
                warn,
            )),
            AdmissionPlan::Refuse {
                reason,
                committed,
                unavailable,
                stop,
                warn,
            } => Err(admission_refusal(
                reason,
                committed,
                settings_revision,
                now,
                unavailable,
                stop,
                warn,
            )),
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_rule(old(self), final(self), reserved, debit, result)))]
    pub fn settle(&mut self, reserved: u64, debit: u64) -> Result<(), BudgetError> {
        let remaining = self
            .reserved
            .checked_sub(reserved)
            .ok_or(BudgetError::Unavailable)?;
        let spent =
            rules::bounded_add(self.spent, debit, SAFE_TOTAL).ok_or(BudgetError::Unavailable)?;
        self.reserved = remaining;
        self.spent = spent;
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures released_rule(old(self), final(self), reserved, result)))]
    pub fn release(&mut self, reserved: u64) -> Result<(), BudgetError> {
        self.reserved = self
            .reserved
            .checked_sub(reserved)
            .ok_or(BudgetError::Unavailable)?;
        Ok(())
    }

    /// Late, larger usage is already incurred: no admission check applies.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_rule(old(self), final(self), extra, result)))]
    pub fn retain(&mut self, extra: u64) -> Result<(), BudgetError> {
        self.reserved =
            rules::bounded_add(self.reserved, extra, SAFE_TOTAL).ok_or(BudgetError::Unavailable)?;
        Ok(())
    }

    /// Re-evaluate time-driven transitions. Entering is monotonic; a spend
    /// closure lifts only under a strictly newer settings revision, while
    /// `MeteringUnavailable` lifts as soon as its cause clears.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evaluation_rule(old(self), final(self), policy, settings_revision, now, result), result.is_ok()))]
    pub fn evaluate(
        &mut self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        now: u64,
    ) -> Result<Evaluation, BudgetError> {
        let evidence = evaluation_evidence(self, policy, now);
        Ok(apply_evaluation(self, evidence, now, settings_revision))
    }

    /// A later observation supersedes an earlier one for the admission figure.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_cloud_rule(old(self), final(self), observation, result)))]
    pub fn record_cloud(&mut self, observation: CloudObservation) -> Result<(), BudgetError> {
        if observation.observed_through < self.period_start
            || observation.observed_through > self.period_end
            || observation.units > SAFE_TOTAL
        {
            return Err(BudgetError::InvalidPolicy);
        }
        if let Some(current) = &self.cloud {
            if observation.observed_through < current.observed_through {
                return Ok(());
            }
        }
        self.cloud = Some(observation);
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_commitment_closed_rule(self, result)))]
    pub fn closed_for_commitments(&self) -> bool {
        contains_closure(self, ClosureReason::SpendStop)
            || contains_closure(self, ClosureReason::MeteringUnavailable)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_registration_closed_rule(self, result)))]
    pub fn closed_for_registration(&self) -> bool {
        !self.closures.is_empty()
    }
}

/// The spend decision and closures to add when the current commitment is known.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitmentDecision {
    Unavailable,
    Exhausted { stop: bool, warn: bool },
    Allowed { total: u64, warn: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commitment_decision_rule(committed, liability, levels, existing_warning, result)))]
pub fn decide_commitment(
    committed: u64,
    liability: u64,
    levels: SpendLevels,
    existing_warning: bool,
) -> CommitmentDecision {
    let Some(total) = rules::bounded_add(committed, liability, SAFE_TOTAL) else {
        return CommitmentDecision::Unavailable;
    };
    // Stop running work only when actual commitment reaches disposable spend.
    let (refused, stop, warn) =
        rules::spend_gate(committed, total, levels.warning, levels.disposable);
    let warn = warn && !existing_warning;
    if refused {
        CommitmentDecision::Exhausted { stop, warn }
    } else {
        CommitmentDecision::Allowed { total, warn }
    }
}

/// Determine the current end and commitment without changing the ledger.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admissible_rule(ledger, policy, now, result)))]
pub fn admissible(
    ledger: &PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
    now: u64,
) -> Result<(u64, u64), BudgetError> {
    let end = planned_period_end(ledger, policy)?;
    if now >= end {
        return Err(BudgetError::Unavailable);
    }
    let amount = ledger.committed(policy, now)?;
    Ok((end, amount))
}

/// The row key is the period start. Its end can move only without open liability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adopted_period_rule(old(ledger), final(ledger), policy, result)))]
pub fn adopt_period(
    ledger: &mut PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
) -> Result<(), BudgetError> {
    ledger.period_end = planned_period_end(ledger, policy)?;
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures planned_period_end_rule(ledger, policy, result)))]
pub fn planned_period_end(
    ledger: &PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
) -> Result<u64, BudgetError> {
    let (start, end) = policy.period_bounds()?;
    rules::adopt_period(
        ledger.period_start,
        ledger.period_end,
        start,
        end,
        ledger.spent != 0 || ledger.reserved != 0 || ledger.adjustments != 0,
    )
    .ok_or(BudgetError::Unavailable)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closure_evidence_rule(reason, since, settings_revision, committed, result)))]
pub fn closure(
    reason: ClosureReason,
    since: u64,
    settings_revision: u64,
    committed: u64,
) -> Closure {
    Closure {
        reason,
        since,
        settings_revision,
        committed_at_entry: committed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_reason_rule(first, second, result)))]
pub fn same_reason(first: ClosureReason, second: ClosureReason) -> bool {
    matches!(
        (first, second),
        (ClosureReason::SpendStop, ClosureReason::SpendStop)
            | (ClosureReason::SpendWarning, ClosureReason::SpendWarning)
            | (
                ClosureReason::MeteringUnavailable,
                ClosureReason::MeteringUnavailable
            )
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionPlan {
    Approve {
        period_end: u64,
        total: u64,
        warn: bool,
    },
    Refuse {
        reason: BudgetError,
        committed: u64,
        unavailable: bool,
        stop: bool,
        warn: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures plan_admission_rule(ledger, policy, liability, now, result)))]
pub fn plan_admission(
    ledger: &PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
    liability: u64,
    now: u64,
) -> AdmissionPlan {
    if contains_closure(ledger, ClosureReason::SpendStop) {
        return AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted,
            committed: 0,
            unavailable: false,
            stop: false,
            warn: false,
        };
    }
    if contains_closure(ledger, ClosureReason::MeteringUnavailable) {
        return unavailable_plan(0, false);
    }
    let Ok((period_end, committed)) = admissible(ledger, policy, now) else {
        return unavailable_plan(0, true);
    };
    let Ok(levels) = policy.levels() else {
        return unavailable_plan(committed, true);
    };
    let existing_warning = contains_closure(ledger, ClosureReason::SpendWarning);
    match decide_commitment(committed, liability, levels, existing_warning) {
        CommitmentDecision::Unavailable => unavailable_plan(committed, true),
        CommitmentDecision::Exhausted { stop, warn } => AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted,
            committed,
            unavailable: false,
            stop,
            warn,
        },
        CommitmentDecision::Allowed { total, warn } => AdmissionPlan::Approve {
            period_end,
            total,
            warn,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unavailable_plan_rule(committed, enter, result)))]
pub fn unavailable_plan(committed: u64, enter: bool) -> AdmissionPlan {
    AdmissionPlan::Refuse {
        reason: BudgetError::Unavailable,
        committed,
        unavailable: enter,
        stop: false,
        warn: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    refusal_evidence_rule(reason, committed, revision, now, unavailable, stop, warn, result)
))]
pub fn admission_refusal(
    reason: BudgetError,
    committed: u64,
    revision: u64,
    now: u64,
    unavailable: bool,
    stop: bool,
    warn: bool,
) -> Refusal {
    let mut closures = Vec::new();
    if unavailable {
        closures.push(closure(
            ClosureReason::MeteringUnavailable,
            now,
            revision,
            committed,
        ));
    }
    if stop {
        closures.push(closure(ClosureReason::SpendStop, now, revision, committed));
    }
    if warn {
        closures.push(closure(
            ClosureReason::SpendWarning,
            now,
            revision,
            committed,
        ));
    }
    Refusal { reason, closures }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    admission_update_rule(old(ledger), final(ledger), period_end, liability, revision, now, total, warn, result@)
))]
pub fn apply_admission(
    ledger: &mut PlatformPeriodLedger,
    period_end: u64,
    liability: u64,
    revision: u64,
    now: u64,
    total: u64,
    warn: bool,
) -> Vec<Closure> {
    ledger.period_end = period_end;
    ledger.reserved = ledger.reserved.saturating_add(liability);
    ledger.settings_revision = ledger.settings_revision.max(revision);
    let mut entered = Vec::new();
    if warn {
        let warning = closure(ClosureReason::SpendWarning, now, revision, total);
        ledger.closures.push(warning.clone());
        entered.push(warning);
    }
    entered
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closure_present(ledger, reason, result)))]
pub fn contains_closure(ledger: &PlatformPeriodLedger, reason: ClosureReason) -> bool {
    closure_exists(&ledger.closures, reason)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    evaluation_evidence_rule(old(ledger), policy, now, final(ledger).period_end, result),
    same_period_context(old(ledger), final(ledger)),
    final(ledger).spent == old(ledger).spent,
    final(ledger).reserved == old(ledger).reserved,
))]
pub fn evaluation_evidence(
    ledger: &mut PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
    now: u64,
) -> Option<(u64, SpendLevels)> {
    adopt_period(ledger, policy).ok()?;
    let committed = ledger.committed(policy, now).ok()?;
    let levels = policy.levels().ok()?;
    Some((committed, levels))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    applied_evaluation_rule(old(ledger), final(ledger), evidence, now, revision, result)
))]
pub fn apply_evaluation(
    ledger: &mut PlatformPeriodLedger,
    evidence: Option<(u64, SpendLevels)>,
    now: u64,
    revision: u64,
) -> Evaluation {
    let evaluation = evaluate_closures(
        &mut ledger.closures,
        ledger.period_end,
        evidence,
        now,
        revision,
    );
    ledger.settings_revision = ledger.settings_revision.max(revision);
    ledger.evaluated_at = now;
    evaluation
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    evaluate_closures_rule(old(closures)@, final(closures)@, end, evidence, now, revision, result)
))]
pub fn evaluate_closures(
    closures: &mut Vec<Closure>,
    end: u64,
    evidence: Option<(u64, SpendLevels)>,
    now: u64,
    revision: u64,
) -> Evaluation {
    let mut evaluation = Evaluation {
        entered: Vec::new(),
        lifted: Vec::new(),
    };
    let fault = evidence.is_none() || now >= end;
    let committed = match evidence {
        Some((units, _)) => units,
        None => 0,
    };
    transition(
        closures,
        ClosureReason::MeteringUnavailable,
        fault,
        !fault,
        false,
        (now, revision, committed),
        &mut evaluation,
    );
    if let Some((_, levels)) = evidence {
        transition(
            closures,
            ClosureReason::SpendWarning,
            committed >= levels.warning,
            committed < levels.warning,
            true,
            (now, revision, committed),
            &mut evaluation,
        );
        transition(
            closures,
            ClosureReason::SpendStop,
            committed >= levels.disposable,
            committed < levels.disposable,
            true,
            (now, revision, committed),
            &mut evaluation,
        );
    }
    evaluation
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures transition_rule(old(closures)@, final(closures)@, reason, enter, lift, strict,
        (now, revision, committed), old(evaluation), final(evaluation))
))]
pub fn transition(
    closures: &mut Vec<Closure>,
    reason: ClosureReason,
    enter: bool,
    lift: bool,
    strict: bool,
    (now, revision, committed): (u64, u64, u64),
    evaluation: &mut Evaluation,
) {
    if closure_exists(closures, reason) {
        if lift && lift_allowed(closures, reason, revision, strict) {
            remove_closures(closures, reason);
            evaluation.lifted.push(reason);
        }
    } else if enter {
        let entered = closure(reason, now, revision, committed);
        closures.push(entered.clone());
        evaluation.entered.push(entered);
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    closure_exists_rule(closures@, reason, result)
))]
pub fn closure_exists(closures: &[Closure], reason: ClosureReason) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= closures.len(),
            !super::spend::has_closure(closures@, reason, index as int),
        decreases closures.len() - index
    ))]
    while index < closures.len() {
        if same_reason(closures[index].reason, reason) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lift_allowed_rule(closures@, reason, revision, strict, result)))]
pub fn lift_allowed(
    closures: &[Closure],
    reason: ClosureReason,
    revision: u64,
    strict: bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= closures.len(),
            !has_lift_revision(closures@, reason, revision, strict, index as int),
        decreases closures.len() - index
    ))]
    while index < closures.len() {
        let existing = &closures[index];
        if same_reason(existing.reason, reason)
            && (revision > existing.settings_revision
                || (!strict && revision == existing.settings_revision))
        {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures removed_closures_rule(old(closures)@, final(closures)@, reason)))]
pub fn remove_closures(closures: &mut Vec<Closure>, reason: ClosureReason) {
    let mut read = 0;
    let mut write = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant write <= read <= closures.len(), closures.len() == old(closures)@.len(),
            closures@.take(write as int) =~= retained_prefix(old(closures)@, reason, read as nat),
            forall|index: int| read <= index < closures.len() ==>
                #[trigger] closures@[index] == old(closures)@[index],
        decreases closures.len() - read
    ))]
    while read < closures.len() {
        if !same_reason(closures[read].reason, reason) {
            if write != read {
                let kept = closures[read].clone();
                closures[write] = kept;
            }
            write += 1;
        }
        read += 1;
    }
    closures.truncate(write);
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures copy_closure_order_rule(closures@, result@)))]
fn copy_closures(closures: &[Closure]) -> Vec<Closure> {
    let mut copied = Vec::with_capacity(closures.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= closures.len(), copied@ =~= closures@.take(index as int),
        decreases closures.len() - index
    ))]
    while index < closures.len() {
        copied.push(closures[index].clone());
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(copied@ =~= closures@);
    }
    copied
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    copy_period_rule(ledger, &result),
))]
fn copy_period(ledger: &PlatformPeriodLedger) -> PlatformPeriodLedger {
    PlatformPeriodLedger {
        period_start: ledger.period_start,
        period_end: ledger.period_end,
        settings_revision: ledger.settings_revision,
        spent: ledger.spent,
        reserved: ledger.reserved,
        adjustments: ledger.adjustments,
        cloud: ledger.cloud.as_ref().cloned(),
        closures: copy_closures(&ledger.closures),
        evaluated_at: ledger.evaluated_at,
        revision: ledger.revision,
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ClosureReason { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ClosureReason { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Closure { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Closure { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CloudObservation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CloudObservation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PlatformPeriodLedger { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PlatformPeriodLedger { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
