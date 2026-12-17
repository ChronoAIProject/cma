use sha2::{Digest, Sha256};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct OutputUnit<'a> {
    pub agent: &'a str,
    pub turn: u64,
    pub sequence: u64,
    pub wire_cursor: u64,
    pub bytes: Vec<u8>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Reconnect<'a> {
    pub connection: &'a str,
    pub before: u64,
    pub after: u64,
    pub from_replica: &'a str,
    pub serving: Witness<'a, &'a str>,
    pub resume: Interval<'a>,
    pub gap: Interval<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct Handoff<'a> {
    pub drained_replica: &'a str,
    pub serving_replica: &'a str,
    pub original_turn: u64,
    pub connection: usize,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct LogWitness<'a> {
    pub operation: &'a str,
    pub original_turn: u64,
    pub turn_effects: Vec<&'a str>,
    pub sequences: Vec<u64>,
    pub output: Vec<OutputUnit<'a>>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct LiveStream<'a> {
    pub agent: &'a str,
    pub operation: &'a str,
    pub turn: u64,
    pub original_replica: Witness<'a, &'a str>,
    pub reference: Option<Witness<'a, Vec<u8>>>,
    pub received: Witness<'a, Vec<OutputUnit<'a>>>,
    pub log: Witness<'a, LogWitness<'a>>,
    pub handoff: Witness<'a, Handoff<'a>>,
    pub reconnects: Vec<Reconnect<'a>>,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "live 8.3-5 stream resume is not yet wired into qualify"
    )
)]
pub(crate) fn observe_live_stream(scope: &str, trial: &LiveStream<'_>) -> Verdict<Value> {
    evaluate_stream(scope, trial, true)
}

/// Check a rolling handoff against the output of the original durable turn.
pub(crate) fn observe_handoff(scope: &str, trial: &LiveStream<'_>) -> Verdict<Value> {
    evaluate(scope, trial, 1, false, None)
}

pub(super) fn evaluate_stream(
    scope: &str,
    trial: &LiveStream<'_>,
    deterministic: bool,
) -> Verdict<Value> {
    evaluate(scope, trial, 5, deterministic, Some(300_000_000))
}

fn evaluate(
    scope: &str,
    trial: &LiveStream<'_>,
    reconnect_count: usize,
    deterministic: bool,
    resume_limit_ns: Option<u64>,
) -> Verdict<Value> {
    let original_replica = *trial.original_replica.require(scope, Source::Operator)?;
    check(
        id(trial.agent) && id(trial.operation) && id(original_replica) && trial.turn > 0,
        "stream_identity",
    )?;
    let received = trial.received.require(scope, Source::Client)?;
    let log = trial.log.require(scope, Source::Mongo)?;
    let handoff = trial.handoff.require(scope, Source::Operator)?;
    independent(trial.received.evidence, trial.log.evidence)?;
    independent(trial.received.evidence, trial.handoff.evidence)?;

    check(
        log.operation == trial.operation
            && log.original_turn == trial.turn
            && log.turn_effects.len() == 1
            && id(log.turn_effects[0]),
        "original_turn_preserved",
    )?;
    let Some(first_log) = log.sequences.first() else {
        return Err(Issue::Missing("turn_log"));
    };
    check(
        *first_log == 1
            && log
                .sequences
                .windows(2)
                .all(|pair| pair[0].checked_add(1) == Some(pair[1])),
        "durable_log_continuity",
    )?;
    if received.is_empty() || log.output.is_empty() {
        return Err(Issue::Missing("committed_output_units"));
    }
    check(
        received == &log.output
            && received.windows(2).all(|pair| {
                pair[0].sequence < pair[1].sequence && pair[0].wire_cursor < pair[1].wire_cursor
            })
            && received.iter().all(|unit| {
                unit.agent == trial.agent
                    && unit.turn == trial.turn
                    && log.sequences.binary_search(&unit.sequence).is_ok()
            }),
        "output_unit_identity_or_continuity",
    )?;
    let bytes: Vec<u8> = received
        .iter()
        .flat_map(|row| row.bytes.iter().copied())
        .collect();
    check(!bytes.is_empty(), "stream_output")?;
    let reference = if deterministic {
        let witness = trial
            .reference
            .as_ref()
            .ok_or(Issue::Missing("deterministic_reference"))?;
        independent(trial.received.evidence, witness.evidence)?;
        let reference = witness.require(scope, Source::Operator)?;
        check(reference == &bytes, "exact_output_bytes")?;
        Some(reference)
    } else {
        None
    };
    check(trial.reconnects.len() == reconnect_count, "reconnect_count")?;
    let mut replica = original_replica;
    let mut replicas = BTreeSet::from([replica]);
    let mut previous_after = None;
    let mut previous_end: Option<&Counter<'_>> = None;
    let mut handoff_confirmed = false;
    let mut disconnects = BTreeSet::new();
    let mut connections = BTreeSet::new();
    let mut initiations = BTreeSet::new();
    let mut first_events = BTreeSet::new();
    for (index, reconnect) in trial.reconnects.iter().enumerate() {
        let serving = *reconnect.serving.require(scope, Source::Operator)?;
        independent(trial.received.evidence, reconnect.serving.evidence)?;
        check(
            reconnect.from_replica == replica
                && id(serving)
                && previous_after.is_none_or(|after| reconnect.before >= after),
            "reconnect_lineage",
        )?;
        check(
            received.windows(2).any(|pair| {
                pair[0].wire_cursor == reconnect.before && pair[1].wire_cursor == reconnect.after
            }),
            "reconnect_cursor_boundary",
        )?;
        let disconnect = reconnect.gap.start.witness;
        let initiation = reconnect.resume.start.witness;
        let first_event = reconnect.resume.end.witness;
        check(
            id(reconnect.connection)
                && connections.insert(reconnect.connection)
                && disconnects.insert((disconnect.artifact, disconnect.locator))
                && initiations.insert((initiation.artifact, initiation.locator))
                && first_events.insert((first_event.artifact, first_event.locator))
                && disconnect != initiation
                && initiation != first_event
                && disconnect != first_event
                && reconnect.resume.end == reconnect.gap.end,
            "reconnect_observation_identity",
        )?;
        let resume = reconnect.resume.elapsed(scope, Source::Client)?;
        let gap = reconnect.gap.elapsed(scope, Source::Client)?;
        check(
            reconnect.resume.start.clock_id == reconnect.gap.start.clock_id
                && reconnect.resume.end.ticks_ns == reconnect.gap.end.ticks_ns
                && reconnect.gap.start.ticks_ns <= reconnect.resume.start.ticks_ns
                && gap >= resume
                && previous_end.is_none_or(|end| {
                    end.clock_id == reconnect.gap.start.clock_id
                        && end.ticks_ns < reconnect.gap.start.ticks_ns
                }),
            "reconnect_clock_lineage",
        )?;
        check(
            resume_limit_ns.is_none_or(|limit| resume <= limit),
            "resume_latency",
        )?;
        if handoff.connection == index + 1 {
            handoff_confirmed = handoff.original_turn == trial.turn
                && handoff.drained_replica == reconnect.from_replica
                && handoff.serving_replica == serving
                && reconnect.from_replica != serving;
        }
        replica = serving;
        previous_end = Some(&reconnect.resume.end);
        replicas.insert(replica);
        previous_after = Some(reconnect.after);
    }
    check(handoff_confirmed && replicas.len() >= 2, "graceful_handoff")?;
    let mut facts = json!({
        "disconnect_count": disconnects.len(),
        "reconnect_count": connections.len(),
        "distinct_serving_am_count": replicas.len(),
        "graceful_handoff_confirmed": true,
        "observed_output_sha256": format!("{:x}", Sha256::digest(&bytes)),
        "observed_output_bytes": bytes.len(),
        "duplicate_log_rows": 0,
        "missing_output_units": 0,
        "duplicate_output_units": 0,
        "distinct_turn_count": log.turn_effects.len(),
        "original_turn_preserved": true,
    });
    if let Some(reference) = reference {
        facts["reference_output_sha256"] = json!(format!("{:x}", Sha256::digest(reference)));
        facts["reference_output_bytes"] = json!(reference.len());
    }
    Ok(facts)
}
