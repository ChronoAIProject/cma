//! One platform spend period: model liability mirrored from owner rows, the
//! latest cloud observation and the typed closures that form the platform
//! admission state. Pure accounting; persistence and transactions live below.

#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};

use crate::rules;

#[cfg(not(verus_keep_ghost))]
use super::PlatformAdmissionState;
use super::{BudgetError, PlatformBudgetPolicy, SpendLevels};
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
#[cfg(not(verus_keep_ghost))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: BudgetError,
    pub closures: Vec<Closure>,
}

#[cfg(not(verus_keep_ghost))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evaluation {
    pub entered: Vec<Closure>,
    pub lifted: Vec<ClosureReason>,
}

#[cfg(not(verus_keep_ghost))]
impl Evaluation {
    pub fn changed(&self) -> bool {
        !self.entered.is_empty() || !self.lifted.is_empty()
    }
}

impl PlatformPeriodLedger {
    /// Read decisions cannot depend on an evaluator successfully persisting its
    /// latest result. Derive new closures from current evidence, but leave lifts
    /// to the authoritative evaluator so a read never reopens a persisted stop.
    #[cfg(not(verus_keep_ghost))]
    pub fn admission_state(
        &self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        now: u64,
    ) -> Result<PlatformAdmissionState, BudgetError> {
        let evaluation = self.clone().evaluate(policy, settings_revision, now)?;
        let mut closures = self.closures.clone();
        closures.extend(evaluation.entered);
        Ok(PlatformAdmissionState {
            configured: true,
            closures,
            operator_control: Default::default(),
        })
    }

    #[cfg(not(verus_keep_ghost))]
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

    /// Admit `liability`, an amount each owner already valued in the shared
    /// accounting units (zero for commitments without a model component).
    /// Success mirrors the liability and enters `SpendWarning` in place;
    /// a refusal leaves `self` untouched.
    // formal: blocked — Apply all availability checks and commit only an allowed liability. | usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
    #[cfg(not(verus_keep_ghost))]
    pub fn admit(
        &mut self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        liability: u64,
        now: u64,
    ) -> Result<Vec<Closure>, Refusal> {
        if self.has(ClosureReason::SpendStop) {
            return Err(Refusal {
                reason: BudgetError::PlatformExhausted,
                closures: Vec::new(),
            });
        }
        let mut next = self.clone();
        let committed = match admissible(&mut next, policy, now) {
            Ok(committed) => committed,
            Err(_) => return Err(self.unavailable(settings_revision, now, 0)),
        };
        if self.has(ClosureReason::MeteringUnavailable) {
            return Err(Refusal {
                reason: BudgetError::Unavailable,
                closures: Vec::new(),
            });
        }
        let levels = match policy.levels() {
            Ok(levels) => levels,
            Err(_) => return Err(self.unavailable(settings_revision, now, committed)),
        };
        let decision = decide_commitment(
            committed,
            liability,
            levels,
            self.has(ClosureReason::SpendWarning),
        );
        let (total, warn) = match decision {
            CommitmentDecision::Unavailable => {
                return Err(self.unavailable(settings_revision, now, committed));
            }
            CommitmentDecision::Exhausted { stop, warn } => {
                let mut closures = Vec::with_capacity(2);
                if stop {
                    closures.push(closure(
                        ClosureReason::SpendStop,
                        now,
                        settings_revision,
                        committed,
                    ));
                }
                if warn {
                    closures.push(closure(
                        ClosureReason::SpendWarning,
                        now,
                        settings_revision,
                        committed,
                    ));
                }
                return Err(Refusal {
                    reason: BudgetError::PlatformExhausted,
                    closures,
                });
            }
            CommitmentDecision::Allowed { total, warn } => (total, warn),
        };
        next.reserved = next.reserved.saturating_add(liability);
        next.settings_revision = next.settings_revision.max(settings_revision);
        let mut entered = Vec::new();
        if warn {
            let warning = closure(ClosureReason::SpendWarning, now, settings_revision, total);
            next.closures.push(warning.clone());
            entered.push(warning);
        }
        *self = next;
        Ok(entered)
    }

    #[cfg(not(verus_keep_ghost))]
    fn unavailable(&self, settings_revision: u64, now: u64, committed: u64) -> Refusal {
        let closures = if self.has(ClosureReason::MeteringUnavailable) {
            Vec::new()
        } else {
            vec![closure(
                ClosureReason::MeteringUnavailable,
                now,
                settings_revision,
                committed,
            )]
        };
        Refusal {
            reason: BudgetError::Unavailable,
            closures,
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
    #[cfg(not(verus_keep_ghost))]
    pub fn evaluate(
        &mut self,
        policy: &PlatformBudgetPolicy,
        settings_revision: u64,
        now: u64,
    ) -> Result<Evaluation, BudgetError> {
        let mut evaluation = Evaluation::default();
        let period = adopt_period(self, policy);
        let committed = period
            .and_then(|()| self.committed(policy, now))
            .and_then(|committed| policy.levels().map(|levels| (committed, levels)));
        let fault = committed.is_err() || now >= self.period_end;
        let evidence = committed.map(|(committed, _)| committed).unwrap_or(0);
        self.transition(
            ClosureReason::MeteringUnavailable,
            fault,
            !fault,
            (now, settings_revision, evidence),
            &mut evaluation,
        );
        if let Ok((committed, levels)) = committed {
            for (reason, level) in [
                (ClosureReason::SpendWarning, levels.warning),
                (ClosureReason::SpendStop, levels.disposable),
            ] {
                let newer = self.closures.iter().any(|closure| {
                    closure.reason == reason && settings_revision > closure.settings_revision
                });
                self.transition(
                    reason,
                    committed >= level,
                    newer && committed < level,
                    (now, settings_revision, committed),
                    &mut evaluation,
                );
            }
        }
        self.settings_revision = self.settings_revision.max(settings_revision);
        self.evaluated_at = now;
        Ok(evaluation)
    }

    #[cfg(not(verus_keep_ghost))]
    fn transition(
        &mut self,
        reason: ClosureReason,
        enter: bool,
        lift: bool,
        (now, settings_revision, committed): (u64, u64, u64),
        evaluation: &mut Evaluation,
    ) {
        if self.has(reason) {
            let revision_allows = self.closures.iter().any(|closure| {
                closure.reason == reason && settings_revision >= closure.settings_revision
            });
            if lift && revision_allows {
                self.closures.retain(|closure| closure.reason != reason);
                evaluation.lifted.push(reason);
            }
        } else if enter {
            let entered = closure(reason, now, settings_revision, committed);
            self.closures.push(entered.clone());
            evaluation.entered.push(entered);
        }
    }

    /// A later observation supersedes an earlier one for the admission figure.
    #[cfg(not(verus_keep_ghost))]
    pub fn record_cloud(&mut self, observation: CloudObservation) -> Result<(), BudgetError> {
        if observation.observed_through < self.period_start
            || observation.observed_through > self.period_end
            || observation.units > SAFE_TOTAL
        {
            return Err(BudgetError::InvalidPolicy);
        }
        if self
            .cloud
            .as_ref()
            .is_none_or(|current| observation.observed_through >= current.observed_through)
        {
            self.cloud = Some(observation);
        }
        Ok(())
    }

    #[cfg(not(verus_keep_ghost))]
    pub fn closed_for_commitments(&self) -> bool {
        self.has(ClosureReason::SpendStop) || self.has(ClosureReason::MeteringUnavailable)
    }

    #[cfg(not(verus_keep_ghost))]
    pub fn closed_for_registration(&self) -> bool {
        !self.closures.is_empty()
    }

    #[cfg(not(verus_keep_ghost))]
    fn has(&self, reason: ClosureReason) -> bool {
        self.closures.iter().any(|closure| closure.reason == reason)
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

/// Apply the fail-closed conditions to a scratch ledger and return its commitment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admissible_rule(old(ledger), final(ledger), policy, now, result)))]
pub fn admissible(
    ledger: &mut PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
    now: u64,
) -> Result<u64, BudgetError> {
    adopt_period(ledger, policy)?;
    if now >= ledger.period_end {
        return Err(BudgetError::Unavailable);
    }
    ledger.committed(policy, now)
}

/// The row key is the period start. Its end can move only without open liability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adopted_period_rule(old(ledger), final(ledger), policy, result)))]
pub fn adopt_period(
    ledger: &mut PlatformPeriodLedger,
    policy: &PlatformBudgetPolicy,
) -> Result<(), BudgetError> {
    let (start, end) = policy.period_bounds()?;
    ledger.period_end = rules::adopt_period(
        ledger.period_start,
        ledger.period_end,
        start,
        end,
        ledger.spent != 0 || ledger.reserved != 0 || ledger.adjustments != 0,
    )
    .ok_or(BudgetError::Unavailable)?;
    Ok(())
}

#[cfg(not(verus_keep_ghost))]
fn closure(reason: ClosureReason, since: u64, settings_revision: u64, committed: u64) -> Closure {
    Closure {
        reason,
        since,
        settings_revision,
        committed_at_entry: committed,
    }
}
