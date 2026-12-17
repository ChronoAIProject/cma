use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use super::super::{
    imported::elapsed_between, present, recorded as source, require, CheckError, Checked, Workload,
};
use super::{Evidence, Handoff};
use crate::alv2::{
    idempotency::{self, Issue, Trial, PROJECTION_LOCATOR},
    types::{Clock, FaultKind, FaultStatus, OperationResult, Source, SubjectRole},
};

const OPERATOR: &[Source] = &[Source::Operator, Source::K8sOperator];
const MONGO: &[Source] = &[Source::MongoMajority];

pub(in crate::alv2::multireplica) fn verify(
    directory: &Path,
    result: &OperationResult,
    clocks: &[Clock],
    workload: Workload,
    input: &Evidence<'_>,
) -> Checked<()> {
    let sample = &result.sample;
    for (key, claimed) in [
        ("seeded_historical_count", input.seeded_historical),
        ("seeded_active_count", input.seeded_active),
    ] {
        require(
            source::count(source::fact(&sample.facts, key, MONGO)?)? == claimed,
            "readiness_seed_census_disagreement",
        )?;
    }
    for (key, claimed) in [
        ("required_indexes_verified", input.required_indexes_verified),
        ("migration_verified", input.migration_verified),
    ] {
        require(
            source::boolean(source::fact(&sample.facts, key, MONGO)?)? == claimed,
            "readiness_prerequisites_disagreement",
        )?;
    }
    let started = source::ids(source::fact(
        &sample.facts,
        "started_process_ids",
        OPERATOR,
    )?)?;
    require(
        started
            == input
                .started
                .iter()
                .map(|process| process.incarnation)
                .collect(),
        "readiness_process_census_disagreement",
    )?;
    let retained_route = source::boolean(source::fact(
        &sample.facts,
        "retained_ready_path_exists",
        OPERATOR,
    )?)?;
    require(
        retained_route == input.retained_ready_path_exists,
        "readiness_route_census_disagreement",
    )?;
    for readiness in input.ready {
        let subject = present(
            sample.subjects.iter().find(|subject| {
                subject.resource_ref.as_str() == readiness.process.incarnation
                    && subject.role == SubjectRole::Control
            }),
            "process_readiness_subject",
        )?;
        let observed = source::observation(sample, subject)?;
        let start = source::event(&observed.events, "process_started", OPERATOR)?;
        let first_200 = source::event(&observed.events, "first_readyz_200", &[Source::Runner])?;
        let measure = present(observed.measurements.get("readyz"), "readyz_measurement")?;
        require(
            measure.start == *start
                && measure.end == *first_200
                && Some(elapsed_between(&start.at, &first_200.at, clocks)?)
                    == readiness.first_readyz_200
                && source::id(source::fact(&observed.facts, "replica_id", OPERATOR)?)?
                    == readiness.process.replica
                && source::id(source::fact(
                    &observed.facts,
                    "candidate_image_digest",
                    OPERATOR,
                )?)? == readiness.image_digest
                && source::boolean(source::fact(
                    &observed.facts,
                    "local_prerequisites_verified",
                    OPERATOR,
                )?)? == readiness.local_prerequisites_verified
                && source::boolean(source::fact(
                    &observed.facts,
                    "catchup_pending_at_readiness",
                    MONGO,
                )?)? == readiness.catchup_pending_at_readiness,
            "projected_readyz_disagrees_with_source",
        )?;
        if retained_route {
            require(
                Some(source::boolean(source::fact(
                    &observed.facts,
                    "retained_ready_agrees",
                    &[Source::Runner],
                )?)?)
                    == readiness.retained_ready_agrees,
                "retained_ready_route_disagreement",
            )?;
        }
    }
    if workload == Workload::Roll5k {
        verify_replacement(result, clocks, input)?;
        verify_handoffs(directory, result, input)?;
    }
    Ok(())
}

fn verify_replacement(
    result: &OperationResult,
    clocks: &[Clock],
    input: &Evidence<'_>,
) -> Checked<()> {
    let sample = &result.sample;
    let rolled = source::ids(source::fact(
        &sample.facts,
        "replaced_process_ids",
        OPERATOR,
    )?)?;
    require(
        rolled
            == input
                .replaced
                .iter()
                .map(|process| process.incarnation)
                .collect(),
        "rollout_replacement_census_disagreement",
    )?;
    let mut receipts = result.faults.iter().filter(|fault| {
        fault.kind == FaultKind::RollingRestart && fault.status == FaultStatus::Observed
    });
    let receipt = present(receipts.next(), "rollout_operator_receipt")?;
    require(receipts.next().is_none(), "rollout_duplicate_receipt")?;
    let end = present(receipt.end.as_ref(), "rollout_operator_end")?;
    for process in input.replaced {
        let subject = present(
            sample.subjects.iter().find(|item| {
                item.resource_ref.as_str() == process.incarnation
                    && receipt.subject_refs.contains(&item.subject_ref)
            }),
            "rollout_replacement_subject",
        )?;
        let observed = source::observation(sample, subject)?;
        let event = source::event(&observed.events, "graceful_process_drain", OPERATOR)?;
        source::in_window(&receipt.begin.at, &end.at, &event.at, clocks)?;
        require(
            source::id(source::fact(&observed.facts, "replica_id", OPERATOR)?)? == process.replica,
            "rollout_replacement_identity",
        )?;
    }
    let coverage = source::boolean(source::fact(
        &sample.facts,
        "public_attempt_window_covered",
        &[Source::Runner],
    )?)?;
    let traffic_started = source::event(
        &sample.events,
        "public_attempt_window_started",
        &[Source::Runner],
    )?;
    let traffic_ended = source::event(
        &sample.events,
        "public_attempt_window_ended",
        &[Source::Runner],
    )?;
    elapsed_between(&traffic_started.at, &receipt.begin.at, clocks)?;
    elapsed_between(&end.at, &traffic_ended.at, clocks)?;
    require(
        coverage && coverage == input.public_attempt_window_covered,
        "rollout_public_window_disagreement",
    )?;
    let attempts = source::completed_attempts(sample)?;
    let mut responses = Vec::new();
    for attempt in attempts.into_values() {
        source::in_window(
            &traffic_started.at,
            &traffic_ended.at,
            &attempt.dispatch,
            clocks,
        )?;
        let finish = present(attempt.finished.as_ref(), "rollout_http_attempt_finish")?;
        source::in_window(&attempt.dispatch, &traffic_ended.at, finish, clocks)?;
        responses.push(source::http(attempt)?);
    }
    // Attempt IDs are unique. Ordering of separate client requests is immaterial.
    let actual = super::super::metrics::http_counts(&responses)?;
    let claimed = super::super::metrics::http_counts(input.public_attempts)?;
    require(
        claimed == actual,
        "rollout_http_attempt_census_disagreement",
    )
}

fn verify_handoffs(
    directory: &Path,
    result: &OperationResult,
    input: &Evidence<'_>,
) -> Checked<()> {
    let issue = |issue| match issue {
        Issue::Missing(reason) => CheckError::Blocked(reason),
        Issue::Contradiction(reason) => CheckError::Failed(reason),
    };
    let inventory = source::ids(source::fact(
        &result.sample.facts,
        "handoff_subject_ids",
        OPERATOR,
    )?)?;
    let mut claims = BTreeMap::new();
    for handoff in input.handoffs {
        let turn = handoff
            .turn
            .parse::<u64>()
            .map_err(|_| CheckError::Failed("invalid_rollout_turn"))?;
        require(
            claims.insert((handoff.agent, turn), handoff).is_none(),
            "duplicate_rollout_turn",
        )?;
    }
    let mut verified = BTreeSet::new();
    for artifact in result.sample.raw_refs.iter().filter(|artifact| {
        artifact
            .locator
            .as_ref()
            .is_some_and(|locator| locator.as_str() == PROJECTION_LOCATOR)
    }) {
        // U7's reader verifies one projection at a time. Give it the selected
        // artifact and the original sample, subjects, stamps and source records.
        let mut case = result.clone();
        case.sample.raw_refs.retain(|candidate| {
            candidate == artifact
                || candidate
                    .locator
                    .as_ref()
                    .is_none_or(|locator| locator.as_str() != PROJECTION_LOCATOR)
        });
        let bytes = idempotency::read_projection(directory, &case).map_err(issue)?;
        let projection = idempotency::project_trial(&case, &bytes).map_err(issue)?;
        let Trial::Streaming(stream) = &projection.trial else {
            return Err(CheckError::Failed("rollout_projection_must_observe_stream"));
        };
        let claim = present(
            claims.get(&(stream.agent, stream.turn)),
            "unclaimed_rollout_stream",
        )?;
        let subject = source::subject(&result.sample, claim.subject)?;
        require(
            inventory.contains(claim.subject)
                && verified.insert(claim.subject)
                && subject.resource_ref.as_str() == stream.agent
                && subject
                    .operation_ref
                    .as_ref()
                    .is_some_and(|id| id.as_str() == stream.operation),
            "rollout_stream_subject_disagreement",
        )?;
        let observed = source::observation(&result.sample, subject)?;
        let durable = source::reconciliation(
            result,
            subject,
            crate::alv2::types::Domain::M,
            crate::alv2::types::Stage::Settled,
        )?;
        let sequence = source::numbers(source::fact(&durable.facts, "durable_sequences", MONGO)?)?;
        let runner = &[Source::Runner];
        let termination = source::boolean(source::fact(
            &observed.facts,
            "unexplained_stream_termination",
            runner,
        )?)?;
        for (facts, key, authorities, reference) in [
            (
                &observed.facts,
                "client_output_sha256",
                runner.as_slice(),
                stream.received.evidence,
            ),
            (
                &durable.facts,
                "committed_output_sha256",
                MONGO,
                stream.log.evidence,
            ),
        ] {
            let fact = source::fact(facts, key, authorities)?;
            let artifact = &fact.witness.artifact;
            require(
                artifact.sha256.as_str() == reference.artifact
                    && artifact
                        .locator
                        .as_ref()
                        .is_some_and(|id| id.as_str() == reference.locator)
                    && fact.witness.source_ref.as_str() == reference.source_ref,
                "rollout_output_witness_disagreement",
            )?;
        }
        let checks = idempotency::observe_handoff(result.sample.sample_id.as_str(), stream)
            .map_err(issue)?;
        let digest = checks
            .get("observed_output_sha256")
            .and_then(serde_json::Value::as_str);
        let reconnect = present(stream.reconnects.first(), "rollout_missing_reconnect")?;
        let cursor_before = source::fact(&observed.facts, "last_committed_cursor", MONGO)?;
        let cursor_after = source::fact(&observed.facts, "first_received_cursor", runner)?;
        require(
            digest
                == Some(source::id(source::fact(
                    &observed.facts,
                    "client_output_sha256",
                    runner,
                )?)?)
                && digest
                    == Some(source::id(source::fact(
                        &durable.facts,
                        "committed_output_sha256",
                        MONGO,
                    )?)?)
                && source::id(source::fact(
                    &observed.facts,
                    "drained_process_id",
                    OPERATOR,
                )?)? == claim.from.incarnation
                && source::id(source::fact(
                    &observed.facts,
                    "successor_process_id",
                    OPERATOR,
                )?)? == claim.to.incarnation
                && source::count(cursor_before)? == reconnect.before
                && source::count(cursor_after)? == reconnect.after,
            "rollout_content_or_authority_disagreement",
        )?;
        verify_stream_claim(claim, stream, &sequence, termination)?;
    }
    verified_inventory(&inventory, &verified, claims.len())
}

fn verified_inventory(
    inventory: &BTreeSet<&str>,
    verified: &BTreeSet<&str>,
    claim_count: usize,
) -> Checked<()> {
    if inventory.is_empty() || verified != inventory || verified.len() != claim_count {
        return Err(CheckError::Blocked("missing_rollout_stream_evidence"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_second_rollout_handoff_requires_its_own_stream() {
    let inventory = BTreeSet::from(["turn-a", "turn-b"]);
    assert_eq!(
        verified_inventory(&inventory, &BTreeSet::from(["turn-a"]), 2),
        Err(CheckError::Blocked("missing_rollout_stream_evidence"))
    );
    assert_eq!(verified_inventory(&inventory, &inventory, 2), Ok(()));
}

fn verify_stream_claim(
    claim: &Handoff<'_>,
    stream: &idempotency::LiveStream<'_>,
    sequence: &[u64],
    termination: bool,
) -> Checked<()> {
    let handoff = &stream.handoff.value;
    // The shared continuity check validated one reconnect, the exact original
    // turn and byte-for-byte equality of the client and committed output.
    let reconnect = present(stream.reconnects.first(), "rollout_missing_reconnect")?;
    let received: Vec<_> = stream
        .received
        .value
        .iter()
        .map(|unit| unit.sequence)
        .collect();
    require(
        stream.log.value.sequences == sequence
            && claim.received_sequences == received
            && received.first() == Some(&claim.first_sequence)
            && received.last() == Some(&claim.last_sequence)
            && reconnect.before == claim.before_cursor
            && reconnect.after == claim.after_cursor
            && claim.from.incarnation == handoff.drained_replica
            && claim.to.incarnation == handoff.serving_replica
            && claim.content_digest_agrees
            && claim.graceful_drain_confirmed
            && termination == claim.unexplained_stream_termination,
        "rollout_stream_disagrees_with_handoff",
    )
}
