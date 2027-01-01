//! When a whole activity observation is valid, and when two of them prove a quiet period.
use cma_sandbox_domain::store::runtime_activity::rows::{
    activity_agents_known, activity_group_valid, activity_groups_match, activity_rows_active,
    agent_log_covered, counter_slots, single_log_row, AgentLogRows,
};
use cma_sandbox_domain::store::runtime_activity::{
    ActivityRowObservation, RuntimeActivityCounter, RuntimeActivityCoverage,
    RuntimeActivityDesktop, RuntimeActivityProof, RuntimeActivityRecord, RuntimeActivitySnapshot,
    RuntimeActivitySourceContext, RuntimeActivityVector, RuntimeActivityWatermark,
    RUNTIME_ACTIVITY_MAX_ROWS,
};
use cma_sandbox_domain::store::SandboxStoreError;
use cma_types::SandboxId;

const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REFUSED: Result<(), SandboxStoreError> = Err(SandboxStoreError::InvalidTransaction(
    "runtime activity coverage is incomplete or changed",
));

fn row(id: &str) -> ActivityRowObservation<'_> {
    ActivityRowObservation {
        id,
        metadata_sha256: DIGEST,
        revision: Some(1),
        last_seq: Some(0),
        counters: [None; 11],
        active: false,
    }
}

fn at(id: &str, last_seq: Option<u64>) -> ActivityRowObservation<'_> {
    ActivityRowObservation {
        last_seq,
        ..row(id)
    }
}

#[test]
fn each_counter_keeps_its_own_slot() {
    use RuntimeActivityCounter::*;
    assert_eq!(counter_slots(&[]), [None; 11]);
    let slots = counter_slots(&[
        (Desktop, Some(0)),
        (Maintenance, None),
        (LogProjectionThrough, Some(u64::MAX)),
    ]);
    let mut expected = [None; 11];
    expected[0] = Some(Some(0));
    expected[6] = Some(None);
    expected[10] = Some(Some(u64::MAX));
    assert_eq!(slots, expected);
    let twice = counter_slots(&[(Desktop, Some(1)), (Desktop, Some(2))]);
    assert_eq!(twice[0], Some(Some(2)));
}

#[test]
fn a_collection_is_bounded_ordered_and_valid() {
    assert!(activity_group_valid(&[]));
    assert!(activity_group_valid(&[
        row("Z"),
        row("a"),
        row("aa"),
        row("é")
    ]));
    for refused in [["a", "a"], ["b", "a"], ["a", "Z"], ["a", ""], ["a", "b\n"]] {
        assert!(!activity_group_valid(&refused.map(row)), "{refused:?}");
    }
    let mut unversioned = row("b");
    unversioned.revision = Some(0);
    assert!(!activity_group_valid(&[row("a"), unversioned]));
    let names: Vec<String> = (0..=RUNTIME_ACTIVITY_MAX_ROWS)
        .map(|number| format!("row-{number:04}"))
        .collect();
    let rows: Vec<_> = names.iter().map(|name| row(name)).collect();
    assert!(activity_group_valid(&rows[..RUNTIME_ACTIVITY_MAX_ROWS]));
    assert!(!activity_group_valid(&rows));
}

#[test]
fn lanes_and_logs_name_a_known_agent() {
    let agents = [row("a"), row("b")];
    assert!(activity_agents_known(&agents, &[]));
    assert!(activity_agents_known(&agents, &[row("b"), row("a")]));
    assert!(!activity_agents_known(&agents, &[row("b"), row("c")]));
    assert!(!activity_agents_known(&[], &[row("a")]));
}

#[test]
fn a_repeated_log_row_is_seen() {
    let found = |rows: &[ActivityRowObservation<'_>]| single_log_row(rows, "a");
    assert_eq!(found(&[]), AgentLogRows::Absent);
    assert_eq!(found(&[row("b"), row("A")]), AgentLogRows::Absent);
    assert_eq!(
        found(&[row("b"), at("a", Some(7))]),
        AgentLogRows::Single(Some(7))
    );
    assert_eq!(found(&[at("a", None)]), AgentLogRows::Single(None));
    assert_eq!(
        found(&[row("a"), row("b"), row("a")]),
        AgentLogRows::Repeated
    );
}

#[test]
fn the_log_of_an_agent_ends_at_its_sequence() {
    let (whole, none) = ([at("a", Some(5))], []);
    let agent = at("a", Some(5));
    assert!(agent_log_covered(&agent, &whole, &none));
    assert!(agent_log_covered(&agent, &none, &whole));
    assert!(agent_log_covered(&agent, &[at("b", Some(9))], &whole));
    assert!(!agent_log_covered(&agent, &whole, &whole));
    assert!(!agent_log_covered(&agent, &none, &none));
    assert!(!agent_log_covered(&agent, &none, &[at("a", Some(4))]));
    assert!(!agent_log_covered(&agent, &none, &[at("a", None)]));
    assert!(agent_log_covered(&at("a", Some(0)), &none, &none));
    assert!(!agent_log_covered(&at("a", None), &none, &none));
    let unversioned = ActivityRowObservation {
        revision: None,
        ..agent
    };
    assert!(!agent_log_covered(&unversioned, &none, &whole));
}

fn record(id: &str) -> RuntimeActivityRecord {
    RuntimeActivityRecord {
        id: id.into(),
        metadata_sha256: DIGEST.into(),
        revision: Some(1),
        last_seq: Some(0),
        counters: Default::default(),
        active: false,
    }
}

fn vector() -> RuntimeActivityVector {
    RuntimeActivityVector {
        sandbox_id: SandboxId("sandbox".into()),
        sandbox: record("sandbox"),
        workspaces: vec![record("workspace")],
        agents: vec![record("agent-a"), record("agent-b")],
        command_orders: vec![record("agent-a")],
        commands: vec![record("command")],
        log_heads: vec![record("agent-a")],
        log_tails: vec![record("agent-b")],
        desktop_leases: vec![record("desktop")],
    }
}

fn collections(vector: &mut RuntimeActivityVector) -> [&mut Vec<RuntimeActivityRecord>; 7] {
    [
        &mut vector.workspaces,
        &mut vector.agents,
        &mut vector.command_orders,
        &mut vector.commands,
        &mut vector.log_heads,
        &mut vector.log_tails,
        &mut vector.desktop_leases,
    ]
}

#[test]
fn a_whole_observation_is_checked() {
    assert_eq!(vector().validate(), Ok(()));
    let own: [fn(&mut RuntimeActivityVector); 5] = [
        |vector| vector.sandbox_id = SandboxId("other".into()),
        |vector| vector.sandbox.revision = None,
        |vector| vector.sandbox.last_seq = None,
        |vector| vector.sandbox.metadata_sha256 = "A".repeat(64),
        |vector| vector.agents[1].last_seq = Some(1),
    ];
    for change in own {
        let mut changed = vector();
        change(&mut changed);
        assert_eq!(changed.validate(), REFUSED, "{changed:?}");
    }
    for index in 0..7 {
        let mut repeated = vector();
        let rows = &mut *collections(&mut repeated)[index];
        rows.push(rows[0].clone());
        assert_eq!(repeated.validate(), REFUSED, "collection {index}");
        let mut unversioned = vector();
        collections(&mut unversioned)[index][0].revision = Some(0);
        assert_eq!(unversioned.validate(), REFUSED, "collection {index}");
    }
    for index in [2, 4, 5] {
        let mut foreign = vector();
        collections(&mut foreign)[index].push(record("z-unknown"));
        assert_eq!(foreign.validate(), REFUSED, "collection {index}");
    }
}

#[test]
fn a_collection_above_the_limit_is_refused_and_still_shows_activity() {
    let mut large = vector();
    large.workspaces = (0..RUNTIME_ACTIVITY_MAX_ROWS)
        .map(|number| record(&format!("workspace-{number:04}")))
        .collect();
    assert_eq!(large.validate(), Ok(()));
    for number in 0..100 {
        large
            .workspaces
            .push(record(&format!("workspace-{:04}", 512 + number)));
        assert_eq!(large.validate(), REFUSED);
    }
    // The limit belongs to the check. Activity and equality read every row.
    assert!(!large.has_activity());
    let mut active = large.clone();
    active.workspaces.last_mut().unwrap().active = true;
    assert!(active.has_activity());
    let mut first = proof().initial;
    first.vector = large;
    let mut second = first.clone();
    assert_eq!(first, second);
    second.vector.workspaces.last_mut().unwrap().revision = Some(2);
    assert_ne!(first, second);
}

#[test]
fn any_active_row_shows_activity() {
    assert!(!activity_rows_active(&[]));
    assert!(!activity_rows_active(&[row("a"), row("b")]));
    let active = ActivityRowObservation {
        active: true,
        ..row("b")
    };
    assert!(activity_rows_active(&[row("a"), active]));
    let quiet = proof().initial;
    assert!(!quiet.has_activity());
    let mut open = quiet.clone();
    open.desktop.opening_or_open = 1;
    assert!(open.has_activity());
    assert!(!open.vector.has_activity());
    let mut own = quiet.clone();
    own.vector.sandbox.active = true;
    assert!(own.has_activity());
    for index in 0..7 {
        let mut busy = quiet.clone();
        let rows = &mut *collections(&mut busy.vector)[index];
        rows.last_mut().unwrap().active = true;
        assert!(busy.has_activity(), "collection {index}");
    }
}

#[test]
fn a_changed_row_is_a_change() {
    let rows = [row("a"), row("b")];
    assert!(activity_groups_match(&rows, &rows));
    assert!(!activity_groups_match(&rows, &rows[..1]));
    assert!(!activity_groups_match(&rows[..1], &rows));
    assert!(!activity_groups_match(&rows, &[row("b"), row("a")]));
    assert!(!activity_groups_match(&rows, &[row("a"), at("b", None)]));
    let value = proof();
    for index in 0..7 {
        let mut drifted = value.clone();
        let rows = &mut *collections(&mut drifted.final_observation.vector)[index];
        rows[0].metadata_sha256 = "b".repeat(64);
        assert_eq!(drifted.final_observation.validate(), Ok(()));
        assert_eq!(drifted.validate_at(NOW), REFUSED, "collection {index}");
    }
}

const NOW: i64 = 1_000_000;

fn proof() -> RuntimeActivityProof {
    let first = RuntimeActivitySnapshot {
        source: RuntimeActivitySourceContext {
            source_id: "source".into(),
            adapter_version: "1".into(),
            policy_id: "policy".into(),
            producer_id: "producer".into(),
            database_id: "database".into(),
            api_image: "image".into(),
            source_revision: "revision".into(),
            process_incarnation: "process-1".into(),
            serving_processes: 1,
            replica_mode: false,
            clock_uncertainty_ms: 0,
            coverage: RuntimeActivityCoverage::MonotonicWritersV1,
        },
        capture_started_at_ms: 100_000,
        capture_completed_at_ms: 100_000,
        watermark: RuntimeActivityWatermark {
            seconds: 100,
            increment: 1,
        },
        storage_incarnation: "storage-1".into(),
        desktop: RuntimeActivityDesktop {
            process_incarnation: "process-1".into(),
            tracking_incarnation: "tracker-1".into(),
            activity_epoch: 0,
            opening_or_open: 0,
        },
        vector: vector(),
    };
    let mut last = first.clone();
    last.capture_started_at_ms = NOW;
    last.capture_completed_at_ms = NOW;
    last.watermark.seconds = 1_000;
    RuntimeActivityProof {
        schema_version: 1,
        initial: first,
        final_observation: last,
    }
}

#[test]
fn an_observation_has_one_source_and_a_short_capture() {
    let valid = proof().initial;
    assert_eq!(valid.validate(), Ok(()));
    let mut longest = valid.clone();
    longest.capture_completed_at_ms += 5_000;
    assert_eq!(longest.validate(), Ok(()));
    let changes: [fn(&mut RuntimeActivitySnapshot); 18] = [
        |value| value.capture_completed_at_ms += 5_001,
        |value| value.capture_completed_at_ms -= 1,
        |value| value.capture_started_at_ms = 0,
        |value| value.watermark.seconds = 0,
        |value| value.storage_incarnation.clear(),
        |value| value.desktop.tracking_incarnation.clear(),
        |value| value.desktop.process_incarnation = "process-2".into(),
        |value| value.source.source_id = " ".into(),
        |value| value.source.adapter_version.clear(),
        |value| value.source.policy_id = "a\n".into(),
        |value| value.source.producer_id = "p".repeat(513),
        |value| value.source.database_id.clear(),
        |value| value.source.api_image.clear(),
        |value| value.source.source_revision.clear(),
        |value| value.source.serving_processes = 2,
        |value| value.source.replica_mode = true,
        |value| value.source.clock_uncertainty_ms = 1_001,
        |value| value.vector.sandbox.id = "other".into(),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = valid.clone();
        change(&mut changed);
        assert_eq!(changed.validate(), REFUSED, "change {index}");
    }
}

#[test]
fn a_change_ends_the_quiet_period() {
    let changes: [fn(&mut RuntimeActivitySnapshot); 6] = [
        |value| value.source.policy_id = "other".into(),
        |value| value.storage_incarnation = "storage-2".into(),
        |value| value.desktop.activity_epoch = 1,
        |value| value.desktop.tracking_incarnation = "tracker-2".into(),
        |value| value.vector.sandbox.last_seq = Some(1),
        |value| {
            value.watermark = RuntimeActivityWatermark {
                seconds: 100,
                increment: 0,
            }
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = proof();
        change(&mut changed.final_observation);
        assert_eq!(changed.final_observation.validate(), Ok(()));
        assert_eq!(changed.validate_at(NOW), REFUSED, "change {index}");
        let value = proof();
        let mut current = value.final_observation.clone();
        change(&mut current);
        assert_eq!(value.compare_current(&current, NOW), REFUSED);
    }
}

#[test]
fn two_stored_observations_are_compared_exactly() {
    let value = proof().initial;
    assert_eq!(value, value.clone());
    let changes: [fn(&mut RuntimeActivitySnapshot); 9] = [
        |value| value.capture_started_at_ms += 1,
        |value| value.capture_completed_at_ms += 1,
        |value| value.watermark.seconds += 1,
        |value| value.watermark.increment += 1,
        |value| value.storage_incarnation.push('x'),
        |value| value.source.clock_uncertainty_ms += 1,
        |value| value.desktop.opening_or_open += 1,
        |value| value.vector.commands[0].active = true,
        |value| {
            let counters = &mut value.vector.sandbox.counters;
            counters.insert(RuntimeActivityCounter::Desktop, None);
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = value.clone();
        change(&mut changed);
        assert_ne!(changed, value, "change {index}");
    }
}

#[test]
fn a_quiet_period_is_proved_by_two_fresh_observations() {
    let value = proof();
    assert_eq!(value.source_context(), &value.final_observation.source);
    assert_eq!(value.validate_at(NOW), Ok(()));
    assert_eq!(value.validate_at(NOW + 30_000), Ok(()));
    assert_eq!(value.validate_at(NOW + 30_001), REFUSED);
    assert_eq!(value.validate_at(NOW - 1), REFUSED);
    let changes: [fn(&mut RuntimeActivityProof); 5] = [
        |value| value.schema_version = 0,
        |value| value.schema_version = 2,
        |value| value.initial.capture_completed_at_ms += 1,
        |value| {
            value.initial.vector.sandbox.active = true;
            value.final_observation.vector.sandbox.active = true;
        },
        |value| {
            value.initial.desktop.opening_or_open = 1;
            value.final_observation.desktop.opening_or_open = 1;
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = proof();
        change(&mut changed);
        assert_eq!(changed.validate_at(NOW), REFUSED, "change {index}");
    }
}

#[test]
fn a_proof_holds_while_nothing_changes() {
    let value = proof();
    let mut current = value.final_observation.clone();
    current.capture_started_at_ms += 10;
    current.capture_completed_at_ms += 20;
    current.watermark.increment += 1;
    assert_eq!(value.compare_current(&current, NOW + 20), Ok(()));
    assert_eq!(value.compare_current(&current, NOW + 30_001), REFUSED);
    let mut broken = current.clone();
    broken.capture_completed_at_ms += 5_000;
    assert_eq!(value.compare_current(&broken, NOW + 20), REFUSED);
    let mut unproved = value;
    unproved.schema_version = 2;
    assert_eq!(unproved.compare_current(&current, NOW + 20), REFUSED);
}
