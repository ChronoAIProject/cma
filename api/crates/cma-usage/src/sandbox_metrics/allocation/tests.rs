use super::*;
use crate::{
    sandbox_usage::{UsageEventKind, UsageTotals},
    SandboxId, SubjectId,
};

// Two captured ledger histories with private identifiers omitted. Revisions 6
// and 7 are checkpoint observations at the boundary between intervals 5 and 8.
const BATCH4: &[(u64, UsageEventKind, u64, u64)] = &[
    (1, UsageEventKind::Created, 1_798_636_091, 1_798_636_091),
    (2, UsageEventKind::Baseline, 1_798_636_096, 1_798_636_096),
    (3, UsageEventKind::Checkpoint, 1_798_636_096, 1_798_636_096),
    (4, UsageEventKind::Checkpoint, 1_798_636_096, 1_798_636_096),
    (5, UsageEventKind::Checkpoint, 1_798_636_096, 1_798_636_098),
    (6, UsageEventKind::Checkpoint, 1_798_636_098, 1_798_636_098),
    (7, UsageEventKind::Checkpoint, 1_798_636_098, 1_798_636_098),
    (8, UsageEventKind::Checkpoint, 1_798_636_098, 1_798_636_099),
    (9, UsageEventKind::Checkpoint, 1_798_636_099, 1_798_636_099),
    (10, UsageEventKind::Checkpoint, 1_798_636_099, 1_798_636_099),
    (11, UsageEventKind::Checkpoint, 1_798_636_099, 1_798_636_103),
    (12, UsageEventKind::Checkpoint, 1_798_636_103, 1_798_636_144),
    (13, UsageEventKind::Checkpoint, 1_798_636_144, 1_798_636_150),
    (14, UsageEventKind::Checkpoint, 1_798_636_150, 1_798_636_176),
    (15, UsageEventKind::Checkpoint, 1_798_636_176, 1_798_636_182),
    (16, UsageEventKind::Checkpoint, 1_798_636_182, 1_798_636_191),
    (17, UsageEventKind::Checkpoint, 1_798_636_191, 1_798_636_198),
    (18, UsageEventKind::Checkpoint, 1_798_636_198, 1_798_636_336),
];

const BATCH3: &[(u64, UsageEventKind, u64, u64)] = &[
    (1, UsageEventKind::Created, 1_798_612_251, 1_798_612_251),
    (2, UsageEventKind::Baseline, 1_798_612_256, 1_798_612_256),
    (3, UsageEventKind::Checkpoint, 1_798_612_256, 1_798_612_256),
    (4, UsageEventKind::Checkpoint, 1_798_612_256, 1_798_612_256),
    (5, UsageEventKind::Checkpoint, 1_798_612_256, 1_798_612_257),
    (6, UsageEventKind::Checkpoint, 1_798_612_257, 1_798_612_257),
    (7, UsageEventKind::Checkpoint, 1_798_612_257, 1_798_612_257),
    (8, UsageEventKind::Checkpoint, 1_798_612_257, 1_798_612_258),
    (9, UsageEventKind::Checkpoint, 1_798_612_258, 1_798_612_258),
    (10, UsageEventKind::Checkpoint, 1_798_612_258, 1_798_612_258),
    (11, UsageEventKind::Checkpoint, 1_798_612_258, 1_798_612_259),
    (12, UsageEventKind::Checkpoint, 1_798_612_259, 1_798_612_297),
    (13, UsageEventKind::Checkpoint, 1_798_612_297, 1_798_612_304),
    (14, UsageEventKind::Checkpoint, 1_798_612_304, 1_798_612_329),
    (15, UsageEventKind::Checkpoint, 1_798_612_329, 1_798_612_336),
    (16, UsageEventKind::Checkpoint, 1_798_612_336, 1_798_612_345),
    (17, UsageEventKind::Checkpoint, 1_798_612_345, 1_798_612_351),
    (18, UsageEventKind::Checkpoint, 1_798_612_351, 1_798_612_493),
];

fn ledger(rows: &[(u64, UsageEventKind, u64, u64)]) -> (SandboxUsage, Vec<UsageEvent>) {
    let allocation = Allocation {
        running: true,
        cpu_millis: 100,
        memory_mib: 3072,
        disk_gib: 64,
    };
    let (revision, _, _, last_observed_at) = *rows.last().unwrap();
    let state = SandboxUsage {
        sandbox_id: SandboxId("sbx_allocation_fixture".into()),
        owner: SubjectId("owner_fixture".into()),
        name: "allocation fixture".into(),
        status: "active".into(),
        allocation: allocation.clone(),
        created_at: rows[0].2,
        tracking_started_at: rows[0].2,
        last_observed_at,
        source_seq: revision,
        source_revision: revision,
        revision,
        has_started: true,
        complete_lifecycle: false,
        totals: UsageTotals::default(),
    };
    let events = rows
        .iter()
        .map(|&(revision, kind, started_at, ended_at)| {
            let allocation = if revision < 3 {
                Allocation::default()
            } else {
                allocation.clone()
            };
            let quantity = allocation.usage(ended_at - started_at).unwrap();
            UsageEvent {
                sandbox_id: state.sandbox_id.clone(),
                owner: state.owner.clone(),
                revision,
                source_seq: revision,
                kind,
                started_at,
                ended_at,
                allocation: allocation.clone(),
                next_allocation: allocation,
                status: state.status.clone(),
                quantity,
            }
        })
        .collect();
    (state, events)
}

#[test]
fn consecutive_zero_duration_revisions_preserve_coverage() {
    for (rows, to) in [(BATCH4, 1_798_636_267), (BATCH3, 1_798_612_427)] {
        let (state, events) = ledger(rows);
        let from = rows[1].2;
        let range = Range { from, to };
        let expected = vec![Expectation {
            from,
            to,
            running: Some(true),
            home: Some(true),
        }];
        let baseline = project(&state, &events, range);
        assert_eq!(baseline.expectations, expected);
        assert!(baseline.period.complete);
        assert_eq!(baseline.period.unknown_seconds, 0);
        assert_eq!(baseline.period.projected_tail_seconds, 0);
        assert_eq!(baseline.period.uptime_seconds, 171.0);
        assert_eq!(baseline.period.disk_retained_seconds, 171.0);
        assert!((baseline.period.cpu_core_hours - 0.00475).abs() < 1e-12);
        assert!((baseline.period.memory_gib_hours - 0.1425).abs() < 1e-12);
        assert!((baseline.period.disk_gib_hours - 3.04).abs() < 1e-12);

        // The raw cursor excludes zero-length observations on either edge.
        let queried: Vec<_> = events
            .iter()
            .filter(|e| e.ended_at > from && e.started_at < to)
            .cloned()
            .collect();
        let raw = project(&state, &queried, range);
        assert_eq!(raw.period, baseline.period);
        assert_eq!(raw.expectations, expected);

        let created = project(
            &state,
            &events,
            Range {
                from: state.created_at,
                to,
            },
        );
        assert_eq!(
            created.expectations[0],
            Expectation {
                from: state.created_at,
                to: from,
                running: None,
                home: None
            }
        );
        let mut expected_period = baseline.period;
        expected_period.complete = false;
        expected_period.unknown_seconds = 5;
        assert_eq!(created.period, expected_period);
    }
}

#[test]
fn missing_interior_revisions_refuse_completeness_even_with_zero_unknown_seconds() {
    for (rows, to) in [(BATCH4, 1_798_636_267), (BATCH3, 1_798_612_427)] {
        let (state, events) = ledger(rows);
        let range = Range {
            from: rows[1].2,
            to,
        };
        let complete = project(&state, &events, range);
        for missing in [6, 7] {
            let remaining: Vec<_> = events
                .iter()
                .filter(|e| e.revision != missing)
                .cloned()
                .collect();
            let mut expected = complete.period.clone();
            expected.complete = false;
            let incomplete = project(&state, &remaining, range);
            assert_eq!(incomplete.period, expected, "missing revision {missing}");
            assert_eq!(incomplete.period.unknown_seconds, 0);
            assert_eq!(incomplete.expectations, complete.expectations);
        }
    }
}

#[test]
fn zero_duration_head_connects_the_snapshot_tail() {
    let (state, events) = ledger(&BATCH4[..7]);
    let from = state.tracking_started_at + 5;
    let to = state.last_observed_at + 1;
    let result = project(&state, &events, Range { from, to });
    assert!(result.period.complete);
    assert_eq!(result.period.unknown_seconds, 0);
    assert_eq!(result.period.projected_tail_seconds, 1);
    assert_eq!(result.period.uptime_seconds, 3.0);
}

#[test]
fn midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision() {
    const CUT: u64 = 86_400;
    let checkpoint = UsageEventKind::Checkpoint;
    let from = CUT - 60;
    let to = CUT + 60;
    for (rows, complete, unknown) in [
        (
            vec![
                (3, checkpoint, from, from),
                (5, checkpoint, from, CUT),
                (6, checkpoint, CUT, CUT),
                (7, checkpoint, CUT, CUT),
                (8, checkpoint, CUT, to),
                (10, checkpoint, to, to),
            ],
            true,
            0,
        ),
        (
            vec![
                (5, checkpoint, from, CUT),
                (6, checkpoint, CUT, CUT),
                (8, checkpoint, CUT, to),
            ],
            false,
            0,
        ),
        (vec![(5, checkpoint, from, to)], true, 0),
        (
            vec![
                (5, checkpoint, from, CUT - 10),
                (6, checkpoint, CUT, CUT),
                (7, checkpoint, CUT, CUT),
                (8, checkpoint, CUT + 10, to),
            ],
            false,
            20,
        ),
    ] {
        let (state, events) = ledger(&rows);
        let whole = project(&state, &events, Range { from, to });
        let mut split = AllocatedPeriod {
            complete: true,
            ..Default::default()
        };
        let mut continuity = None;
        let mut expectations = Vec::new();
        for range in [Range { from, to: CUT }, Range { from: CUT, to }] {
            project(&state, &events, range).merge_into(
                &mut split,
                &mut continuity,
                &mut expectations,
            );
        }
        assert_eq!(whole.period.complete, complete);
        assert_eq!(whole.period.unknown_seconds, unknown);
        assert_eq!(split.complete, whole.period.complete);
        assert_eq!(split.unknown_seconds, whole.period.unknown_seconds);
        assert_eq!(split.uptime_seconds, whole.period.uptime_seconds);
        assert_eq!(
            split.disk_retained_seconds,
            whole.period.disk_retained_seconds
        );
        assert!((split.cpu_core_hours - whole.period.cpu_core_hours).abs() < 1e-12);
    }
}

#[test]
fn midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision() {
    const CUT: u64 = 86_400;
    let from = CUT - 60;
    let to = CUT + 60;
    let (mut state, mut events) = ledger(&[
        (5, UsageEventKind::Checkpoint, from, CUT),
        (8, UsageEventKind::Checkpoint, CUT, CUT),
    ]);
    events.pop();
    state.last_observed_at = CUT;
    let whole = project(&state, &events, Range { from, to });
    let mut split = AllocatedPeriod {
        complete: true,
        ..Default::default()
    };
    let mut continuity = None;
    let mut expectations = Vec::new();
    for range in [Range { from, to: CUT }, Range { from: CUT, to }] {
        project(&state, &events, range).merge_into(&mut split, &mut continuity, &mut expectations);
    }
    assert_eq!(whole.period.unknown_seconds, 60);
    assert!(!whole.period.complete);
    assert_eq!(split, whole.period);
    assert_eq!(expectations, whole.expectations);
}

#[test]
fn foreign_midnight_observation_cannot_fill_a_revision_gap() {
    const CUT: u64 = 86_400;
    let from = CUT - 60;
    let to = CUT + 60;
    let (state, mut events) = ledger(&[
        (5, UsageEventKind::Checkpoint, from, CUT),
        (6, UsageEventKind::Checkpoint, CUT, CUT),
        (7, UsageEventKind::Checkpoint, CUT, to),
    ]);
    events[1].owner = SubjectId("foreign_owner".into());
    let whole = project(&state, &events, Range { from, to });
    let mut split = AllocatedPeriod {
        complete: true,
        ..Default::default()
    };
    let mut continuity = None;
    let mut expectations = Vec::new();
    for range in [Range { from, to: CUT }, Range { from: CUT, to }] {
        project(&state, &events, range).merge_into(&mut split, &mut continuity, &mut expectations);
    }
    assert!(!whole.period.complete);
    assert!(!split.complete);
    assert_eq!(split.uptime_seconds, 120.0);
    assert_eq!(split.unknown_seconds, 0);
}
