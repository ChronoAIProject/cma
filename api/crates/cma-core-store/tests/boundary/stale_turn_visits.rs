//! How the sweeps share their time among the open turns, on a clock that the test moves.

use std::{cmp::Ordering, collections::BTreeMap, time::Duration};

use cma_core_store::stale_turns::{
    evidence::Candidate,
    progress::TurnReading,
    rules::{left_behind, page_visit, visit_counts, Lane, Visit, VisitAction, VisitStep},
    scan::{OwnedPosition, Page},
    visits::{CheckEnd, Choice, TurnChecks, TurnVisits, VisitLimits},
};
use futures_util::future::BoxFuture;
use mongodb::bson::{doc, DateTime, Document, RawDocumentBuf};
use tokio::time::{advance, sleep, timeout_at, Instant};

const START: &str = "2026-01-01T00:00:00Z";
const PAGE: u64 = 128;
const LIMITS: VisitLimits = VisitLimits {
    window: Duration::from_secs(5),
    checks: 4,
    round: Duration::from_secs(60),
};

/// An open turn with a log of this many rows.
#[derive(Clone)]
struct Turn {
    agent: String,
    head: u64,
    /// The time before the first row is read.
    before: Duration,
    /// The time of one page of rows.
    page: Duration,
    /// The stored size of one row.
    row_bytes: usize,
    end: CheckEnd,
}

impl Turn {
    fn new(number: usize, head: u64, before: u64, page: u64) -> Self {
        Self {
            agent: format!("agt_{number:03}"),
            head,
            before: Duration::from_millis(before),
            page: Duration::from_millis(page),
            row_bytes: 0,
            end: CheckEnd::Open,
        }
    }

    fn command(&self) -> String {
        self.agent.replace("agt", "cmd")
    }

    fn row(&self) -> Document {
        doc! {
            "_id": self.command(), "agent_id": &self.agent, "agent_order": 1_i64,
            "status": "in_progress",
            "record": {
                "receipt": {"envelope": {"command": {"type": "message"}}},
                "work": {"dispatch": {
                    "fenced_at": START, "delivery": "write_confirmed",
                    "turn_sequence": 1_i64, "runtime_generation": 1_i64,
                }},
            },
        }
    }
}

/// One Manager with its own turns, its scan position and its visits.
struct Manager {
    checks: Checks,
    visits: TurnVisits,
    position: OwnedPosition,
}

struct Checks {
    turns: BTreeMap<String, Turn>,
    ready: bool,
    /// Every row holds its turn back.
    held: bool,
    /// The turn of each check, the first row it asked for, and how it ended.
    made: Vec<(String, u64, CheckEnd)>,
}

impl TurnChecks for Checks {
    type Plan = ();
    type Error = ();

    fn is_ready(&self) -> bool {
        self.ready
    }

    fn choose(&mut self, row: &Document) -> Result<Option<Choice<()>>, ()> {
        if row.contains_key("broken") {
            return Err(());
        }
        let now = DateTime::parse_rfc3339_str("2026-01-01T01:00:00Z").unwrap();
        let held = self.held;
        Ok(Candidate::from_row(row, now).map(|candidate| (candidate, (!held).then_some(()))))
    }

    fn check<'a>(
        &'a mut self,
        candidate: &'a Candidate,
        (): (),
        reading: &'a mut TurnReading,
        stop: Instant,
    ) -> BoxFuture<'a, CheckEnd> {
        Box::pin(async move {
            let turn = self.turns[candidate.command.as_str()].clone();
            let first = next_row(reading, turn.head);
            let end = timeout_at(stop, async {
                sleep(turn.before).await;
                while let Some(page) = reading.next_page(None, turn.head) {
                    sleep(turn.page).await;
                    for seq in page.first..=page.last.min(page.first + PAGE as i64 - 1) {
                        let row = reading.take(stored(&turn, seq)).unwrap();
                        reading.observe(&row).unwrap();
                    }
                }
                turn.end
            })
            .await
            .unwrap_or(CheckEnd::OutOfTime);
            self.made.push((turn.agent, first, end));
            end
        })
    }
}

fn next_row(reading: &TurnReading, head: u64) -> u64 {
    reading
        .next_page(None, head)
        .map_or(head + 1, |page| u64::try_from(page.first).unwrap())
}

fn stored(turn: &Turn, seq: i64) -> RawDocumentBuf {
    let mut row = doc! {"seq": seq, "at": START, "kind": "agent_message"};
    if seq == 1 {
        row = doc! {
            "seq": seq, "at": START, "kind": "turn_started",
            "turn": 1_i64, "origin": format!("command:{}", turn.command()),
        };
    }
    row.insert("pad", "p".repeat(turn.row_bytes));
    mongodb::bson::serialize_to_raw_document_buf(&row).unwrap()
}

impl Manager {
    fn new(turns: impl IntoIterator<Item = Turn>) -> Self {
        let turns = turns.into_iter().map(|turn| (turn.command(), turn));
        Self {
            checks: Checks {
                turns: turns.collect(),
                ready: true,
                held: false,
                made: Vec::new(),
            },
            visits: TurnVisits::default(),
            position: OwnedPosition::default(),
        }
    }

    /// The rows of the page that starts after the last examined one.
    fn page(&self, after: Option<&str>) -> Page {
        let rows = self.checks.turns.values();
        let rows = rows.filter(|turn| after.is_none_or(|after| turn.agent.as_str() > after));
        Page {
            rows: rows.map(Turn::row).collect(),
            eof: true,
        }
    }

    async fn visit(&mut self, rows: &[Document]) -> Result<usize, ()> {
        self.visits.page(rows, LIMITS, &mut self.checks).await
    }

    /// One sweep of each lane. The second lane is empty. Returns the checks that were made.
    async fn round(&mut self, after: &mut Option<String>) -> Vec<(String, u64, CheckEnd)> {
        let started = Instant::now();
        let page = self.page(after.as_deref());
        let examined = self.visit(&page.rows).await.unwrap();
        let restarts = self
            .position
            .advance(Lane::InProgress, &page, examined)
            .unwrap();
        if restarts {
            self.visits.pass_ended();
            *after = None;
        } else if examined > 0 {
            let last = page.rows[examined - 1].get_str("agent_id").unwrap();
            *after = Some(last.to_owned());
        }
        advance(LIMITS.round - started.elapsed()).await;
        std::mem::take(&mut self.checks.made)
    }
}

/// 61 turns, and the log of each one needs more than one window. A turn is visited again after more
/// than an hour, and its next check still asks for the first row that it has not read.
#[tokio::test(start_paused = true)]
async fn a_reading_is_kept_until_its_turn_is_visited_again() {
    let mut manager = Manager::new((0..61).map(|number| Turn::new(number, 14 * PAGE, 200, 450)));
    let begun = Instant::now();
    let mut after = None;
    let mut first_rows = Vec::new();
    for _ in 0..3 * 61 {
        let visit = Instant::now() - begun;
        for (agent, first, end) in manager.round(&mut after).await {
            if agent == "agt_000" {
                first_rows.push((visit.as_secs(), first, end));
            }
        }
    }
    let [(_, 1, CheckEnd::OutOfTime), (second, next, end), ..] = first_rows[..] else {
        panic!("{first_rows:?}");
    };
    assert!(second >= 3600, "{first_rows:?}");
    assert_eq!((next, end), (10 * PAGE + 1, CheckEnd::Open));
    assert_eq!(manager.visits.readings.len(), 61);
}

/// The first turn needs most of the window, so the second one cannot reach its log in the rest. It
/// is the first one of the next sweep, and the scan still goes on after it.
#[tokio::test(start_paused = true)]
async fn a_check_cut_short_by_earlier_work_is_the_first_of_the_next_sweep() {
    let mut manager = Manager::new([
        Turn::new(0, 1, 3200, 800),
        Turn::new(1, 20 * PAGE, 3200, 800),
    ]);
    let mut after = None;
    let agent = |number: usize| format!("agt_{number:03}");
    let (open, cut) = (CheckEnd::Open, CheckEnd::OutOfTime);
    let first = manager.round(&mut after).await;
    assert_eq!(first, [(agent(0), 1, open), (agent(1), 1, cut)]);
    // The whole window belongs to the second turn. It reads, and then the scan moves past it.
    let second = manager.round(&mut after).await;
    assert_eq!(second, [(agent(1), 1, cut)]);
    let third = manager.round(&mut after).await;
    assert_eq!(third, [(agent(0), 2, open), (agent(1), 2 * PAGE + 1, cut)]);
    let fourth = manager.round(&mut after).await;
    assert_eq!(fourth, [(agent(1), 2 * PAGE + 1, cut)]);
    for visit in [Visit::Passed, Visit::Checked, Visit::CutShort] {
        assert!(visit_counts(true, visit));
        assert_eq!(visit_counts(false, visit), visit != Visit::CutShort);
    }
}

#[test]
fn the_next_sweep_starts_with_the_first_turn_that_had_no_whole_visit() {
    use Visit::{Checked, CutShort, Passed};
    for (visits, behind) in [
        (&[][..], 0),
        (&[Passed, Checked, Checked], 3),
        (&[CutShort], 1),
        (&[Passed, Passed, CutShort], 3),
        (&[Checked, CutShort], 1),
        (&[Passed, Checked, Passed, CutShort], 3),
        (&[CutShort, CutShort], 1),
        (&[Checked, CutShort, Checked], 1),
    ] {
        assert_eq!(left_behind(visits), behind, "{visits:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_is_no_longer_open_here_loses_its_reading() {
    let mut manager = Manager::new((0..3).map(|number| Turn::new(number, 1, 0, 1)));
    let mut after = None;
    assert_eq!(manager.round(&mut after).await.len(), 3);
    assert_eq!(manager.visits.readings.len(), 3);
    // One turn has ended by its own result, and one ends with the check.
    manager.checks.turns.remove("cmd_000");
    manager.checks.turns.get_mut("cmd_001").unwrap().end = CheckEnd::Settled;
    assert_eq!(manager.round(&mut after).await.len(), 2);
    assert_eq!(manager.visits.readings.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_its_row_holds_back_keeps_its_reading() {
    let mut manager = Manager::new([Turn::new(0, 5, 0, 1)]);
    let mut after = None;
    assert_eq!(manager.round(&mut after).await.len(), 1);
    manager.checks.held = true;
    for _ in 0..3 {
        assert_eq!(manager.round(&mut after).await, []);
    }
    manager.checks.held = false;
    let again = ("agt_000".to_owned(), 6, CheckEnd::Open);
    assert_eq!(manager.round(&mut after).await, [again]);
}

#[tokio::test(start_paused = true)]
async fn a_resting_turn_keeps_its_reading_and_its_place() {
    let mut large = Turn::new(0, 3, 0, 1);
    large.row_bytes = 900 * 1024;
    let mut manager = Manager::new([large, Turn::new(1, 1, 0, 1)]);
    let mut after = None;
    assert_eq!(manager.round(&mut after).await.len(), 2);
    assert_eq!(manager.visits.resting.len(), 2);
    // 2.6 MiB rest for two rounds from the end of the check, an ordinary check for none.
    let agents = |made: Vec<(String, u64, CheckEnd)>| -> Vec<(String, u64)> {
        made.into_iter()
            .map(|(agent, first, _)| (agent, first))
            .collect()
    };
    let small = ("agt_001".to_owned(), 2);
    assert_eq!(agents(manager.round(&mut after).await), [small.clone()]);
    assert_eq!(agents(manager.round(&mut after).await), [small.clone()]);
    let rested = agents(manager.round(&mut after).await);
    assert_eq!(rested, [("agt_000".to_owned(), 4), small]);
}

#[tokio::test(start_paused = true)]
async fn clock_equality_ends_rest_and_closes_the_page() {
    let deadline = Instant::now();
    let ordering = Instant::now().cmp(&deadline);
    assert_eq!(ordering, Ordering::Equal);
    assert_eq!(
        page_visit(VisitStep::RetainRest(ordering)),
        VisitAction::ExpireRest
    );
    assert_eq!(
        page_visit(VisitStep::AtDeadline(ordering)),
        VisitAction::Stop
    );
}

#[tokio::test(start_paused = true)]
async fn a_page_ends_after_four_checks_or_without_authority() {
    let mut manager = Manager::new((0..6).map(|number| Turn::new(number, 1, 0, 1)));
    let rows = manager.page(None).rows;
    // A row without a turn to check is left behind, and it takes none of the four checks.
    let mut mixed = rows.clone();
    mixed[0].remove("record");
    assert_eq!(manager.visit(&mixed).await, Ok(5));
    assert_eq!(manager.visit(&rows).await, Ok(4));
    assert_eq!(manager.visit(&[doc! {"broken": true}]).await, Err(()));
    let broken = [doc! {"broken": true}];
    let immediately_expired = VisitLimits {
        window: Duration::ZERO,
        ..LIMITS
    };
    assert_eq!(
        manager
            .visits
            .page(&broken, immediately_expired, &mut manager.checks)
            .await,
        Ok(0)
    );
    let no_checks = VisitLimits {
        checks: 0,
        ..LIMITS
    };
    assert_eq!(
        manager
            .visits
            .page(&broken, no_checks, &mut manager.checks)
            .await,
        Ok(0)
    );

    manager.checks.ready = false;
    assert_eq!(manager.visit(&rows).await, Ok(0));
}
