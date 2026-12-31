use cma_conversation_domain::agent_log_event::{AgentLogEvent, AgentLogRecord};
use cma_conversation_domain::agent_usage::{
    turn_usage_counted, usage_advanced, usage_consumed, usage_from_summary,
    usage_generation_opened, usage_observed, usage_sum, usage_summary_source_valid, usage_totals,
    TurnUsage, UsageCounters, UsageFold, UsageProgress, UsageRecord, UsageSnapshot, UsageTotals,
};
use cma_types::AgentId;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Shown {
    input: u64,
    output: u64,
    context: u64,
    window: Option<u64>,
}

impl From<UsageTotals> for Shown {
    fn from(totals: UsageTotals) -> Self {
        Self {
            input: totals.input_tokens,
            output: totals.output_tokens,
            context: totals.context_used,
            window: totals.context_window,
        }
    }
}

struct Entry {
    agent: AgentId,
    sequence: u64,
    at: &'static str,
    usage: Option<Shown>,
}

impl AgentLogRecord for Entry {
    fn agent_id(&self) -> &AgentId {
        &self.agent
    }
    fn sequence(&self) -> u64 {
        self.sequence
    }
    fn appended_at(&self) -> &str {
        self.at
    }
    fn event(&self) -> AgentLogEvent<'_> {
        AgentLogEvent::Other
    }
}

impl UsageRecord for Entry {
    type Usage = Shown;
    fn cumulative_usage(&self) -> Option<Shown> {
        self.usage
    }
}

const COUNTERS: UsageCounters = UsageCounters {
    closed_input: 10,
    closed_output: 1,
    generation: Some(2),
    input_peak: 5,
    output_peak: 3,
    context_used: 7,
    context_window: Some(100),
};
const FIRST: UsageSnapshot = UsageSnapshot {
    input_tokens: 130,
    output_tokens: 25,
    last_input_tokens: 40,
    last_output_tokens: 6,
    counters_reset: false,
};
const PROGRESS: UsageProgress = UsageProgress {
    source_input: 100,
    source_output: 20,
    input_tokens: 500,
    output_tokens: 60,
    turn: Some(TurnUsage {
        turn_sequence: 4,
        input_tokens: 50,
        output_tokens: 7,
    }),
};

fn turn(turn_sequence: u64, input_tokens: u64, output_tokens: u64) -> Option<TurnUsage> {
    Some(TurnUsage {
        turn_sequence,
        input_tokens,
        output_tokens,
    })
}

#[test]
fn generations_add_up_and_never_wrap() {
    assert_eq!(usage_sum(u64::MAX - 1, 1), u64::MAX);
    assert_eq!(usage_sum(u64::MAX, u64::MAX), u64::MAX);
    assert_eq!(usage_sum(0, 0), 0);
    let opened = usage_generation_opened(COUNTERS, 3).unwrap();
    assert_eq!((opened.closed_input, opened.closed_output), (15, 4));
    assert_eq!((opened.input_peak, opened.output_peak), (0, 0));
    assert_eq!((opened.context_used, opened.context_window), (0, None));
    assert_eq!(opened.generation, Some(3));
    for generation in [0, 1, 2] {
        assert_eq!(usage_generation_opened(COUNTERS, generation), None);
    }
    assert_eq!(usage_totals(COUNTERS).input_tokens, 15);

    let mut fold = UsageFold::<Shown>::default();
    assert_eq!(
        fold.observe(1, 1, 1, None).unwrap_err(),
        "agent usage precedes its conversation"
    );
    fold.open_generation(1).unwrap();
    fold.observe(9, 4, 50, Some(200)).unwrap();
    assert_eq!(
        fold.open_generation(1).unwrap_err(),
        "agent usage generation is not increasing"
    );
    fold.open_generation(2).unwrap();
    assert_eq!(
        fold.reading(),
        Shown {
            input: 9,
            output: 4,
            context: 0,
            window: None
        }
    );
    fold.observe(3, 1, 20, None).unwrap();
    assert_eq!((fold.reading().input, fold.reading().output), (12, 5));
    let cumulative = Shown {
        input: 70,
        ..Shown::default()
    };
    fold.observed = Some(cumulative);
    fold.observe(100, 100, 100, None).unwrap();
    assert_eq!(fold.reading(), cumulative);
}

#[test]
fn a_generation_keeps_its_highest_counters() {
    let report = UsageTotals {
        input_tokens: 9,
        output_tokens: 2,
        context_used: 0,
        context_window: None,
    };
    let next = usage_observed(COUNTERS, report).unwrap();
    assert_eq!((next.input_peak, next.output_peak), (9, 3));
    assert_eq!((next.context_used, next.context_window), (7, Some(100)));
    assert_eq!((next.closed_input, next.generation), (10, Some(2)));
    let fuller = UsageTotals {
        context_used: 3,
        context_window: Some(50),
        ..report
    };
    let next = usage_observed(COUNTERS, fuller).unwrap();
    assert_eq!((next.context_used, next.context_window), (3, Some(50)));
    let closed = UsageCounters {
        generation: None,
        ..COUNTERS
    };
    assert_eq!(usage_observed(closed, report), None);
}

#[test]
fn the_stored_fold_keeps_its_fields() {
    let mut fold = UsageFold::<Shown>::default();
    fold.open_generation(1).unwrap();
    fold.observe(9, 4, 50, Some(200)).unwrap();
    let stored = serde_json::to_value(&fold).unwrap();
    assert_eq!(
        stored,
        serde_json::json!({
            "observed": null, "closed_input": 0, "closed_output": 0, "generation": 1,
            "input_peak": 9, "output_peak": 4, "context_used": 50, "context_window": 200
        })
    );
    assert_eq!(
        serde_json::from_value::<UsageFold<Shown>>(stored.clone()).unwrap(),
        fold
    );
    let mut unknown = stored;
    unknown["extra"] = 1.into();
    assert!(serde_json::from_value::<UsageFold<Shown>>(unknown).is_err());
}

#[test]
fn a_summary_counts_only_from_its_own_committed_log() {
    assert!(usage_summary_source_valid(true, 1, 1, true));
    for (same_agent, sequence, last, timed) in [
        (false, 1, 1, true),
        (true, 0, 1, true),
        (true, 2, 1, true),
        (true, 1, 1, false),
    ] {
        assert!(!usage_summary_source_valid(
            same_agent, sequence, last, timed
        ));
    }
    let agent = AgentId("agt_usage".into());
    let usage = Shown {
        input: 7,
        ..Shown::default()
    };
    let entry = |sequence, at, usage| Entry {
        agent: agent.clone(),
        sequence,
        at,
        usage,
    };
    let at = "2026-08-23T01:02:03Z";
    let read = |entry: &Entry| usage_from_summary(&agent, 9, entry);
    assert_eq!(read(&entry(9, at, Some(usage))), Ok(usage));
    let refused = "usage summary source identity is invalid";
    assert_eq!(read(&entry(10, at, Some(usage))).unwrap_err(), refused);
    assert_eq!(
        read(&entry(9, "yesterday", Some(usage))).unwrap_err(),
        refused
    );
    assert_eq!(
        usage_from_summary(&AgentId("agt_other".into()), 9, &entry(9, at, Some(usage)))
            .unwrap_err(),
        refused
    );
    assert_eq!(
        read(&entry(9, at, None)).unwrap_err(),
        "usage summary has no cumulative observation"
    );
}

#[test]
fn only_new_consumption_counts() {
    let previous = Some(PROGRESS);
    assert_eq!(usage_consumed(None, false, FIRST), Some((130, 25)));
    assert_eq!(usage_consumed(previous, true, FIRST), Some((30, 5)));
    assert_eq!(usage_consumed(previous, false, FIRST), Some((130, 25)));
    let fallen = UsageSnapshot {
        output_tokens: 19,
        ..FIRST
    };
    assert_eq!(usage_consumed(previous, true, fallen), None);
    let reset = UsageSnapshot {
        input_tokens: 0,
        output_tokens: 0,
        counters_reset: true,
        ..FIRST
    };
    assert_eq!(usage_consumed(previous, true, reset), Some((0, 0)));
    let unexplained = UsageSnapshot {
        counters_reset: false,
        ..reset
    };
    assert_eq!(usage_consumed(previous, true, unexplained), None);
    let restarted = UsageSnapshot {
        input_tokens: 5,
        ..reset
    };
    assert_eq!(usage_consumed(previous, true, restarted), None);

    let next = usage_advanced(previous, true, true, Some(4), FIRST).unwrap();
    assert_eq!((next.source_input, next.source_output), (130, 25));
    assert_eq!((next.input_tokens, next.output_tokens), (530, 65));
    assert_eq!(next.turn, turn(4, 80, 12));
    let next = usage_advanced(previous, true, true, Some(4), reset).unwrap();
    assert_eq!((next.source_input, next.input_tokens), (0, 500));
    assert_eq!(next.turn, PROGRESS.turn);
    assert_eq!(usage_advanced(previous, true, true, Some(4), fallen), None);
    let next = usage_advanced(None, false, false, Some(4), FIRST).unwrap();
    assert_eq!((next.input_tokens, next.turn), (130, turn(4, 40, 6)));
}

#[test]
fn a_turn_gets_only_its_own_consumption() {
    let previous = Some(PROGRESS);
    let counted = |previous, active, same_source| {
        turn_usage_counted(previous, active, same_source, (30, 5), FIRST)
    };
    assert_eq!(counted(previous, Some(4), true), turn(4, 80, 12));
    assert_eq!(counted(previous, Some(4), false), turn(4, 80, 12));
    assert_eq!(counted(previous, Some(9), true), turn(9, 0, 0));
    assert_eq!(counted(previous, Some(9), false), turn(9, 30, 5));
    assert_eq!(counted(previous, None, false), PROGRESS.turn);
    assert_eq!(counted(None, Some(9), true), turn(9, 40, 6));
    assert_eq!(counted(None, None, false), None);
}
