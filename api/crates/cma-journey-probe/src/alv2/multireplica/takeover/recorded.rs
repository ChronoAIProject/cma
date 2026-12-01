use std::collections::BTreeSet;

use super::super::{
    imported::elapsed_between, present, recorded as source, require, CheckError, Checked, Process,
};
use super::{Evidence, FinalState, OperationKind};
use crate::alv2::types::{
    Clock, Domain, FaultKind, FaultStatus, OperationResult, Source, Stage, SubjectRole, Utc,
};

const MONGO: &[Source] = &[Source::MongoMajority];
const OPERATOR: &[Source] = &[Source::K8sOperator, Source::Operator];
const RUNTIME: &[Source] = &[Source::Runtime];

pub(in crate::alv2::multireplica) fn verify(
    result: &OperationResult,
    clocks: &[Clock],
    input: &Evidence<'_>,
) -> Checked<()> {
    let sample = &result.sample;
    let dead = present(input.dead, "missing_process_death_witness")?;
    let mut losses = result.faults.iter().filter(|fault| {
        fault.kind == FaultKind::AmAbruptLoss && fault.status == FaultStatus::Observed
    });
    let loss = present(losses.next(), "missing_process_death_witness")?;
    require(losses.next().is_none(), "multiple_takeover_process_losses")?;
    let death = present(loss.observed.as_ref(), "missing_process_death_witness")?;
    let death_subject = present(
        sample.subjects.iter().find(|subject| {
            loss.subject_refs.contains(&subject.subject_ref)
                && subject.resource_ref.as_str() == dead.incarnation
        }),
        "missing_process_death_subject",
    )?;
    let death_record = source::observation(sample, death_subject)?;
    require(
        OPERATOR.contains(&death.witness.source)
            && death.witness.artifact.locator.is_some()
            && same_observation(
                death,
                source::event(&death_record.events, "process_death", OPERATOR)?,
            )
            && source::id(source::fact(&death_record.facts, "replica_id", OPERATOR)?)?
                == dead.replica
            && source::boolean(source::fact(
                &death_record.facts,
                "worst_renewal_horizon",
                OPERATOR,
            )?)?
            && input.abrupt_loss_verified
            && input.worst_renewal_horizon_verified,
        "takeover_process_death_disagreement",
    )?;
    let members = |name| source::ids(source::fact(&death_record.facts, name, OPERATOR)?);
    let before: BTreeSet<_> = input
        .before
        .iter()
        .map(|process| process.incarnation)
        .collect();
    let after: BTreeSet<_> = input
        .survivors
        .iter()
        .map(|process| process.incarnation)
        .collect();
    require(
        members("processes_before")? == before && members("processes_after")? == after,
        "takeover_process_membership_disagreement",
    )?;
    for process in input.before {
        let subject = present(
            sample.subjects.iter().find(|subject| {
                subject.resource_ref.as_str() == process.incarnation
                    && subject.role == SubjectRole::Control
            }),
            "missing_takeover_process_subject",
        )?;
        let observed = source::observation(sample, subject)?;
        require(
            source::id(source::fact(&observed.facts, "replica_id", OPERATOR)?)? == process.replica,
            "takeover_replica_identity",
        )?;
    }
    let declared: BTreeSet<_> = sample
        .subjects
        .iter()
        .filter(|subject| subject.role == SubjectRole::AffectedOperation)
        .map(|subject| subject.subject_ref.as_str())
        .collect();
    let projected: BTreeSet<_> = input
        .operations
        .iter()
        .map(|operation| operation.subject)
        .collect();
    require(
        projected == declared,
        "takeover_operation_census_disagreement",
    )?;
    let mut affected = BTreeSet::new();
    let mut runtime_required = BTreeSet::new();
    for operation in input.operations {
        let subject = source::subject(sample, operation.subject)?;
        let before = source::reconciliation(result, subject, Domain::M, Stage::Before)?;
        let settled = source::reconciliation(result, subject, Domain::M, Stage::Settled)?;
        let observation = source::observation(sample, subject)?;
        let admitted = source::event(&observation.events, "operation_inflight", MONGO)?;
        let settled_at = source::event(&observation.events, "operation_settled", MONGO)?;
        require(
            admitted.at == before.witness.at && settled_at.at == settled.witness.at,
            "takeover_operation_timeline_disagreement",
        )?;
        elapsed_between(&admitted.at, &death.at, clocks)?;
        elapsed_between(&death.at, &settled_at.at, clocks)?;
        let owner = Process {
            replica: source::id(source::fact(&before.facts, "replica_id", MONGO)?)?,
            incarnation: source::id(source::fact(&before.facts, "process_id", MONGO)?)?,
        };
        let kind = match source::id(source::fact(&before.facts, "operation_kind", MONGO)?)? {
            "create" => OperationKind::Create,
            "start_agent" => OperationKind::StartAgent,
            "revive" => OperationKind::Revive,
            "retire" => OperationKind::Retire,
            _ => return Err(CheckError::Failed("unknown_takeover_operation_kind")),
        };
        let before_id = source::id(source::fact(&before.facts, "operation_id", MONGO)?)?;
        let settled_id = source::id(source::fact(&settled.facts, "operation_id", MONGO)?)?;
        require(
            subject
                .operation_ref
                .as_ref()
                .is_some_and(|id| id.as_str() == before_id)
                && before_id == operation.original_operation_id
                && settled_id == operation.final_operation_id
                && deadline(before)? == operation.original_deadline_utc_ns
                && deadline(settled)? == operation.final_deadline_utc_ns
                && owner == operation.initial_owner
                && kind == operation.kind
                && source::count(source::fact(&before.facts, "shard_id", MONGO)?)?
                    == u64::from(operation.shard),
            "takeover_operation_identity_or_deadline_disagreement",
        )?;
        let outcome = terminal_state(source::id(source::fact(
            &settled.facts,
            "operation_outcome",
            MONGO,
        )?)?)?;
        require(
            Some(outcome) == operation.final_state
                && source::count(source::fact(
                    &settled.facts,
                    "stale_publication_count",
                    MONGO,
                )?)? == operation.stale_publications,
            "takeover_operation_finality_disagreement",
        )?;
        let mut duplicate = 0_u64;
        let mut residual = 0_u64;
        for domain in [Domain::M, Domain::R, Domain::K, Domain::N, Domain::G] {
            let record = source::reconciliation(result, subject, domain, Stage::Settled)?;
            let authorities = &[record.witness.source];
            duplicate = present(
                duplicate.checked_add(source::count(source::fact(
                    &record.facts,
                    "duplicate_effect_count",
                    authorities,
                )?)?),
                "takeover_effect_count_overflow",
            )?;
            residual = present(
                residual.checked_add(source::count(source::fact(
                    &record.facts,
                    "residual_effect_count",
                    authorities,
                )?)?),
                "takeover_effect_count_overflow",
            )?;
        }
        require(
            duplicate == operation.duplicate_effects && residual == operation.residual_effects,
            "takeover_effect_count_disagreement",
        )?;
        if owner == dead {
            affected.insert(operation.shard);
            let runtime = source::reconciliation(result, subject, Domain::R, Stage::Before)?;
            let active = source::boolean(source::fact(
                &runtime.facts,
                "runtime_present",
                &[Source::Runtime, Source::K8sOperator],
            )?)?;
            if active || kind == OperationKind::StartAgent {
                runtime_required.insert(operation.shard);
            }
        }
    }
    let mut recorded = BTreeSet::new();
    let mut confirmations = Vec::new();
    for shard in input.shard_recoveries {
        require(
            affected.contains(&shard.shard) && recorded.insert(shard.shard),
            "takeover_unknown_or_duplicate_shard",
        )?;
        let shard_ref = format!("shard-{}", shard.shard);
        let subject = present(
            sample.subjects.iter().find(|subject| {
                subject.resource_ref.as_str() == shard_ref && subject.role == SubjectRole::Control
            }),
            "missing_takeover_shard_subject",
        )?;
        let observation = source::observation(sample, subject)?;
        let confirmed = source::event(&observation.events, "shard_authority_confirmed", MONGO)?;
        confirmations.push(confirmed);
        let before = source::reconciliation(result, subject, Domain::M, Stage::Before)?;
        let after = source::reconciliation(result, subject, Domain::M, Stage::Settled)?;
        elapsed_between(&before.witness.at, &death.at, clocks)?;
        let after_owner = Process {
            replica: source::id(source::fact(&after.facts, "replica_id", MONGO)?)?,
            incarnation: source::id(source::fact(&after.facts, "process_id", MONGO)?)?,
        };
        require(
            after.witness.at == confirmed.at
                && source::id(source::fact(&before.facts, "process_id", MONGO)?)?
                    == dead.incarnation
                && after_owner == shard.confirmed_owner
                && source::count(source::fact(&before.facts, "owner_epoch", MONGO)?)?
                    == shard.epoch_before
                && source::count(source::fact(&after.facts, "owner_epoch", MONGO)?)?
                    == shard.confirmed_epoch
                && source::boolean(source::fact(&after.facts, "overlapping_authority", MONGO)?)?
                    == shard.overlapping_authority_observed
                && source::boolean(source::fact(
                    &after.facts,
                    "stale_authority_refused",
                    MONGO,
                )?)? == shard.stale_authority_refused
                && matching_confirmation(
                    &death.at,
                    &confirmed.at,
                    clocks,
                    shard.death_to_shard_confirmation,
                )?,
            "takeover_shard_timeline_or_authority_disagreement",
        )?;
        if runtime_required.contains(&shard.shard) || shard.receiver.is_some() {
            let receiver = present(
                shard.receiver.as_ref(),
                "missing_confirmed_runtime_receiver",
            )?;
            let runtime = source::reconciliation(result, subject, Domain::R, Stage::Settled)?;
            let receiver_confirmed =
                source::event(&observation.events, "runtime_receiver_confirmed", RUNTIME)?;
            elapsed_between(&confirmed.at, &receiver_confirmed.at, clocks)?;
            confirmations.push(receiver_confirmed);
            let confirmed = receiver_confirmed;
            require(
                runtime.witness.at == confirmed.at
                    && source::id(source::fact(&runtime.facts, "replica_id", RUNTIME)?)?
                        == receiver.confirmed_owner.replica
                    && source::id(source::fact(&runtime.facts, "process_id", RUNTIME)?)?
                        == receiver.confirmed_owner.incarnation
                    && source::count(source::fact(&runtime.facts, "owner_epoch", RUNTIME)?)?
                        == receiver.confirmed_epoch
                    && elapsed_between(&death.at, &confirmed.at, clocks)?
                        == receiver.death_to_confirmation,
                "takeover_receiver_timeline_or_authority_disagreement",
            )?;
        }
    }
    if recorded != affected {
        return Err(CheckError::Blocked("missing_confirmed_shard_authority"));
    }
    let takeover = present(sample.measurements.get("takeover"), "takeover_measurement")?;
    require(
        same_observation(&takeover.start, death)
            && confirmations
                .iter()
                .any(|event| same_observation(&takeover.end, event)),
        "takeover_summary_authority_endpoint_disagreement",
    )
}

// A sample-wide measure and a subject record cite their own scoped
// witnesses. The actual event clock and source must agree across both.
fn same_observation(left: &crate::alv2::types::Event, right: &crate::alv2::types::Event) -> bool {
    left.at == right.at
        && left.witness.source == right.witness.source
        && left.witness.source_ref == right.witness.source_ref
}

fn deadline(record: &crate::alv2::types::Reconcile) -> Checked<i128> {
    let utc = source::id(source::fact(&record.facts, "absolute_deadline_utc", MONGO)?)?;
    Utc::new(utc)
        .map(|utc| utc.unix_ns())
        .map_err(|_| CheckError::Failed("invalid_takeover_deadline"))
}

fn terminal_state(state: &str) -> Checked<FinalState> {
    match state {
        "terminal" => Ok(FinalState::Terminal),
        "clean_rollback" => Ok(FinalState::CleanRollback),
        _ => Err(CheckError::Failed("takeover_unsettled_operation")),
    }
}

fn matching_confirmation(
    death: &crate::alv2::types::Stamp,
    confirmed: &crate::alv2::types::Stamp,
    clocks: &[Clock],
    projected: Option<super::super::metrics::Window>,
) -> Checked<bool> {
    Ok(Some(elapsed_between(death, confirmed, clocks)?) == projected)
}

#[cfg(test)]
mod tests {
    use super::super::super::metrics::Window;
    use super::*;
    use crate::alv2::evidence::tests::{clock, stamp};

    #[test]
    fn summary_cannot_override_a_contradictory_shard_stamp_or_unsettled_subject() {
        let clocks = [clock("source", Source::MongoMajority)];
        let death = stamp("source", "2026-01-01T00:00:00Z", Some(0), 1);
        let confirmed = stamp("source", "2026-01-01T00:00:05Z", Some(5_000_000_000), 1);
        assert_eq!(
            matching_confirmation(
                &death,
                &confirmed,
                &clocks,
                Some(Window {
                    lower_ns: 4_999_999_999,
                    upper_ns: 4_999_999_999,
                })
            ),
            Ok(false),
        );
        assert_eq!(
            terminal_state("reviving"),
            Err(CheckError::Failed("takeover_unsettled_operation"))
        );
    }
}
