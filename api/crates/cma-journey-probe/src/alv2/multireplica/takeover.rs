use std::collections::{BTreeMap, BTreeSet};

pub(super) mod recorded;

use super::metrics::Window;
use super::{present, ready_replicas, require, CheckError, Checked, Process, MIN_REPLICAS, SECOND};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OperationKind {
    Create,
    StartAgent,
    Revive,
    Retire,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FinalState {
    Terminal,
    CleanRollback,
    Stuck,
}

pub(crate) struct Operation<'a> {
    pub(crate) subject: &'a str,
    pub(crate) kind: OperationKind,
    pub(crate) original_operation_id: &'a str,
    pub(crate) final_operation_id: &'a str,
    pub(crate) original_deadline_utc_ns: i128,
    pub(crate) final_deadline_utc_ns: i128,
    pub(crate) shard: u16,
    pub(crate) initial_owner: Process<'a>,
    pub(crate) final_state: Option<FinalState>,
    pub(crate) five_authorities_reconciled: bool,
    pub(crate) duplicate_effects: u64,
    pub(crate) residual_effects: u64,
    pub(crate) stale_publications: u64,
}

pub(crate) struct Receiver<'a> {
    pub(crate) confirmed_owner: Process<'a>,
    pub(crate) confirmed_epoch: u64,
    pub(crate) death_to_confirmation: Window,
}

pub(crate) struct ShardRecovery<'a> {
    pub(crate) shard: u16,
    pub(crate) confirmed_owner: Process<'a>,
    pub(crate) epoch_before: u64,
    pub(crate) confirmed_epoch: u64,
    pub(crate) death_to_shard_confirmation: Option<Window>,
    pub(crate) receiver_required: bool,
    pub(crate) receiver: Option<Receiver<'a>>,
    pub(crate) overlapping_authority_observed: bool,
    pub(crate) stale_authority_refused: bool,
}

pub(crate) struct Evidence<'a> {
    pub(crate) before: &'a [Process<'a>],
    pub(crate) survivors: &'a [Process<'a>],
    /// Exact process independently observed to die abruptly.
    pub(crate) dead: Option<Process<'a>>,
    pub(crate) abrupt_loss_verified: bool,
    pub(crate) worst_renewal_horizon_verified: bool,
    pub(crate) operations: &'a [Operation<'a>],
    pub(crate) shard_recoveries: &'a [ShardRecovery<'a>],
}

pub(super) fn validate(evidence: Evidence<'_>) -> Checked<()> {
    ready_replicas(evidence.before, MIN_REPLICAS)?;
    ready_replicas(evidence.survivors, MIN_REPLICAS - 1)?;
    let dead = present(evidence.dead, "missing_process_death_witness")?;
    require(
        evidence.abrupt_loss_verified
            && evidence.before.contains(&dead)
            && !evidence.survivors.contains(&dead)
            && evidence.survivors.len() + 1 == evidence.before.len()
            && evidence
                .survivors
                .iter()
                .all(|p| evidence.before.contains(p)),
        "abrupt_loss_membership_mismatch",
    )?;
    if !evidence.worst_renewal_horizon_verified {
        return Err(CheckError::Blocked("missing_worst_renewal_horizon"));
    }
    let affected = validate_operations(&evidence, dead)?;
    validate_shards(&evidence, affected)
}

fn validate_operations(evidence: &Evidence<'_>, dead: Process<'_>) -> Checked<BTreeSet<u16>> {
    require(evidence.operations.len() == 20, "takeover_inflight_census")?;
    let mut subjects = BTreeSet::new();
    let mut operations = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    let mut affected = BTreeSet::new();
    for op in evidence.operations {
        require(
            !op.subject.is_empty()
                && subjects.insert(op.subject)
                && !op.original_operation_id.is_empty()
                && operations.insert(op.original_operation_id)
                && evidence.before.contains(&op.initial_owner)
                && op.shard < 1024,
            "takeover_operation_census_identity",
        )?;
        require(
            op.final_operation_id == op.original_operation_id
                && op.original_deadline_utc_ns > 0
                && op.final_deadline_utc_ns == op.original_deadline_utc_ns,
            "takeover_operation_id_or_deadline_changed",
        )?;
        let outcome = present(op.final_state, "missing_takeover_operation_finality")?;
        require(
            matches!(outcome, FinalState::Terminal | FinalState::CleanRollback)
                && op.duplicate_effects == 0
                && op.residual_effects == 0
                && op.stale_publications == 0,
            "takeover_stuck_or_unsettled_effect",
        )?;
        if !op.five_authorities_reconciled {
            return Err(CheckError::Blocked(
                "takeover_independent_reconciliation_missing",
            ));
        }
        kinds.insert(op.kind);
        if op.initial_owner == dead {
            affected.insert(op.shard);
        }
    }
    require(
        kinds.len() == 4 && !affected.is_empty(),
        "takeover_operation_coverage",
    )?;
    Ok(affected)
}

fn validate_shards(evidence: &Evidence<'_>, affected: BTreeSet<u16>) -> Checked<()> {
    let mut recovered = BTreeMap::new();
    for shard in evidence.shard_recoveries {
        require(
            affected.contains(&shard.shard)
                && recovered.insert(shard.shard, shard).is_none()
                && evidence.survivors.contains(&shard.confirmed_owner)
                && shard.epoch_before > 0
                && shard.confirmed_epoch > shard.epoch_before
                && !shard.overlapping_authority_observed
                && shard.stale_authority_refused,
            "takeover_shard_authority",
        )?;
        validate_confirmation(present(
            shard.death_to_shard_confirmation,
            "missing_confirmed_shard_authority",
        )?)?;
        let affected_agent_work = evidence.operations.iter().any(|operation| {
            Some(operation.initial_owner) == evidence.dead
                && operation.shard == shard.shard
                && operation.kind == OperationKind::StartAgent
        });
        if (affected_agent_work || shard.receiver_required) && shard.receiver.is_none() {
            return Err(CheckError::Blocked("missing_confirmed_runtime_receiver"));
        }
        if let Some(receiver) = &shard.receiver {
            require(
                receiver.confirmed_owner == shard.confirmed_owner
                    && receiver.confirmed_epoch == shard.confirmed_epoch,
                "takeover_runtime_owner_or_epoch_mismatch",
            )?;
            validate_confirmation(receiver.death_to_confirmation)?;
        }
    }
    if recovered.len() != affected.len() {
        return Err(CheckError::Blocked("missing_confirmed_shard_authority"));
    }
    Ok(())
}

fn validate_confirmation(elapsed: Window) -> Checked<()> {
    elapsed.validate()?;
    require(elapsed.upper_ns <= 5 * SECOND, "takeover_over_five_seconds")
}
