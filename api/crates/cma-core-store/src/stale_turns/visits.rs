//! Which open turns one sweep checks, and how long it keeps what it has read of them.

use std::{collections::HashMap, time::Duration};

use futures_util::future::BoxFuture;
use mongodb::bson::Document;
use tokio::time::Instant;

use super::{
    evidence::Candidate,
    progress::TurnReading,
    rules::{left_behind, Visit},
};

/// How one check has ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckEnd {
    /// The turn has ended.
    Settled,
    /// The turn stays open.
    Open,
    /// The time of the sweep was over before the check was.
    OutOfTime,
}

/// What a sweep may spend.
#[derive(Clone, Copy, Debug)]
pub struct VisitLimits {
    /// The time that all checks of a sweep share.
    pub window: Duration,
    pub checks: usize,
    /// The time between two sweeps of the same lane.
    pub round: Duration,
}

/// The open turn of a row, and how to check it now.
pub type Choice<Plan> = (Candidate, Option<Plan>);

/// The checks that a sweep makes of the rows of a page.
pub trait TurnChecks: Send {
    type Plan: Send;
    type Error;

    /// Whether this process may check its turns now.
    fn is_ready(&self) -> bool;

    /// Find the turn of a row, and how to check it unless the row alone holds it back.
    fn choose(&mut self, row: &Document) -> Result<Option<Choice<Self::Plan>>, Self::Error>;

    /// Check one turn until `stop`. The reading keeps every row that was read before the end.
    fn check<'a>(
        &'a mut self,
        candidate: &'a Candidate,
        plan: Self::Plan,
        reading: &'a mut TurnReading,
        stop: Instant,
    ) -> BoxFuture<'a, CheckEnd>;
}

/// The open turns that the sweeps have checked.
#[derive(Default)]
pub struct TurnVisits {
    /// Turns that a check left open after it read more than an ordinary one.
    pub resting: HashMap<Candidate, Instant>,
    /// What the checks of an open turn have read of its log, and whether this pass has seen the turn.
    /// The next check goes on from there.
    pub readings: HashMap<Candidate, (TurnReading, bool)>,
}

impl TurnVisits {
    /// Check the rows of a page in their order, and return how many of them the scan leaves behind.
    // formal: core — Check each open turn that does not rest, within one window for all of them, and note what was done with each row. | standard clock and maps | A visit that does not count leaves its turn without a rest, and its reads count with the next check. Also decided by stale_turns::rules::check_rest. | stale_turns::rules::left_behind
    pub async fn page<C: TurnChecks>(
        &mut self,
        rows: &[Document],
        limits: VisitLimits,
        checks: &mut C,
    ) -> Result<usize, C::Error> {
        let stop = Instant::now() + limits.window;
        self.resting.retain(|_, until| *until > Instant::now());
        let (mut visits, mut made) = (Vec::with_capacity(rows.len()), 0);
        for row in rows {
            if !checks.is_ready() || made == limits.checks || Instant::now() >= stop {
                break;
            }
            let Some((candidate, plan)) = checks.choose(row)? else {
                visits.push(Visit::Passed);
                continue;
            };
            let turn = candidate.turn();
            let Some(plan) = plan.filter(|_| !self.resting.contains_key(&candidate)) else {
                self.readings
                    .entry(turn)
                    .and_modify(|(_, seen)| *seen = true);
                visits.push(Visit::Passed);
                continue;
            };
            // The reading stays in its place, so a check that is dropped loses no row.
            let (reading, seen) = self
                .readings
                .entry(turn.clone())
                .or_insert_with(|| (candidate.reading(), true));
            *seen = true;
            let end = checks.check(&candidate, plan, reading, stop).await;
            made += 1;
            visits.push(match end {
                CheckEnd::OutOfTime => Visit::CutShort,
                CheckEnd::Settled | CheckEnd::Open => Visit::Checked,
            });
            if end == CheckEnd::Settled {
                self.readings.remove(&turn);
            } else if left_behind(&visits) == visits.len() {
                let rested = Instant::now() + limits.round * reading.rest();
                self.resting.insert(candidate, rested);
            }
        }
        Ok(left_behind(&visits))
    }

    /// The scan starts again. A turn that it has not seen since its last start is no longer open here.
    // formal: no decision — Keep the readings of the turns that were seen, and start to count again.
    pub fn pass_ended(&mut self) {
        self.readings.retain(|_, (_, seen)| std::mem::take(seen));
    }
}
