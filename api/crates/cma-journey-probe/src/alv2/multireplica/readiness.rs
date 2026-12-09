use std::collections::{BTreeMap, BTreeSet};

pub(super) mod recorded;

use super::metrics::{healthy_http, HttpAttempt, Window};
use super::{
    present, ready_replicas, require, CheckError, Checked, Process, Workload, MIN_REPLICAS, SECOND,
};

pub(crate) struct ProcessReadiness<'a> {
    pub(crate) process: Process<'a>,
    pub(crate) image_digest: &'a str,
    pub(crate) first_readyz_200: Option<Window>,
    pub(crate) local_prerequisites_verified: bool,
    pub(crate) catchup_pending_at_readiness: bool,
    /// None when the candidate has no second readiness path.
    pub(crate) retained_ready_agrees: Option<bool>,
}

pub(crate) struct Handoff<'a> {
    pub(crate) from: Process<'a>,
    pub(crate) to: Process<'a>,
    pub(crate) subject: &'a str,
    pub(crate) agent: &'a str,
    pub(crate) turn: &'a str,
    pub(crate) before_cursor: u64,
    pub(crate) after_cursor: u64,
    /// Durable sequence range observed independently for the same turn.
    pub(crate) first_sequence: u64,
    pub(crate) last_sequence: u64,
    pub(crate) received_sequences: &'a [u64],
    pub(crate) content_digest_agrees: bool,
    pub(crate) graceful_drain_confirmed: bool,
    pub(crate) unexplained_stream_termination: bool,
}

pub(crate) struct Evidence<'a> {
    pub(crate) seeded_historical: u64,
    pub(crate) seeded_active: u64,
    pub(crate) candidate_am_image: &'a str,
    /// Actual new incarnations from the operator's process witness.
    pub(crate) started: &'a [Process<'a>],
    pub(crate) ready: &'a [ProcessReadiness<'a>],
    pub(crate) retained_ready_path_exists: bool,
    pub(crate) required_indexes_verified: bool,
    pub(crate) migration_verified: bool,
    pub(crate) replaced: &'a [Process<'a>],
    pub(crate) handoffs: &'a [Handoff<'a>],
    pub(crate) public_attempts: &'a [HttpAttempt],
    pub(crate) public_attempt_window_covered: bool,
}

pub(super) fn validate(case: Workload, evidence: Evidence<'_>) -> Checked<()> {
    let minimum = if case == Workload::Roll5k {
        MIN_REPLICAS
    } else {
        1
    };
    ready_replicas(evidence.started, minimum)?;
    require(
        !evidence.candidate_am_image.is_empty()
            && evidence.required_indexes_verified
            && evidence.migration_verified,
        "startup_candidate_prerequisites",
    )?;
    let mut observations = BTreeMap::new();
    for observed in evidence.ready {
        require(
            observations.insert(observed.process, observed).is_none(),
            "duplicate_process_readiness",
        )?;
    }
    if observations.len() < evidence.started.len() {
        return Err(CheckError::Blocked("missing_process_readiness"));
    }
    require(
        observations.len() == evidence.started.len(),
        "unexpected_process_readiness",
    )?;
    for process in evidence.started {
        let observed = present(observations.get(process), "missing_process_readiness")?;
        require(
            observed.image_digest == evidence.candidate_am_image
                && observed.local_prerequisites_verified
                && observed.catchup_pending_at_readiness,
            "process_readiness_prerequisites",
        )?;
        if evidence.retained_ready_path_exists {
            require(
                present(
                    observed.retained_ready_agrees,
                    "missing_retained_ready_observation",
                )?,
                "readiness_route_disagreement",
            )?;
        }
        let elapsed = present(observed.first_readyz_200, "missing_first_readyz_200")?;
        elapsed.validate()?;
        require(
            elapsed.upper_ns <= 2 * SECOND,
            "process_readiness_over_two_seconds",
        )?;
    }
    match case {
        Workload::Startup50k => require(
            evidence.seeded_historical >= 50_000,
            "startup_history_census",
        ),
        Workload::Roll5k => validate_rollout(&evidence),
        _ => Err(CheckError::Failed("incorrect_readiness_variant")),
    }
}

fn validate_rollout(evidence: &Evidence<'_>) -> Checked<()> {
    require(
        evidence.seeded_historical > 0
            && evidence.seeded_active > 0
            && u128::from(evidence.seeded_historical) + u128::from(evidence.seeded_active) >= 5_000,
        "rollout_mixed_record_census",
    )?;
    ready_replicas(evidence.replaced, MIN_REPLICAS)?;
    let successors: BTreeMap<_, _> = evidence
        .started
        .iter()
        .map(|p| (p.replica, p.incarnation))
        .collect();
    require(
        evidence.replaced.len() == successors.len()
            && evidence.replaced.iter().all(|old| {
                successors
                    .get(old.replica)
                    .is_some_and(|new| *new != old.incarnation)
            })
            && evidence.replaced.iter().all(|old| {
                !evidence
                    .started
                    .iter()
                    .any(|new| new.incarnation == old.incarnation)
            }),
        "rolling_replacement_process_mismatch",
    )?;
    if !evidence.public_attempt_window_covered || evidence.handoffs.is_empty() {
        return Err(CheckError::Blocked("missing_rollout_traffic_or_handoff"));
    }
    healthy_http(evidence.public_attempts)?;
    let mut turns = BTreeSet::new();
    for handoff in evidence.handoffs {
        require(
            !handoff.turn.is_empty()
                && turns.insert((handoff.agent, handoff.turn))
                && evidence.replaced.contains(&handoff.from)
                && evidence.started.contains(&handoff.to)
                && handoff.graceful_drain_confirmed
                && handoff.from.incarnation != handoff.to.incarnation
                && handoff.content_digest_agrees
                && !handoff.unexplained_stream_termination,
            "unproved_graceful_turn_handoff",
        )?;
        let received = handoff.received_sequences;
        require(
            handoff.first_sequence > 0
                && received.first() == Some(&handoff.first_sequence)
                && received.last() == Some(&handoff.last_sequence)
                && received.windows(2).all(|pair| pair[0] < pair[1]),
            "handoff_cursor_gap_or_duplicate",
        )?;
    }
    Ok(())
}
