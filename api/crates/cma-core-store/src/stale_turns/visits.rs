//! Which open turns one sweep checks, and how long it keeps what it has read of them.

use std::{collections::HashMap, time::Duration};

use futures_util::future::BoxFuture;
use mongodb::bson::Document;
use tokio::time::Instant;

use super::{
    evidence::Candidate,
    progress::TurnReading,
    rules::{left_behind, page_visit, Visit, VisitAction, VisitStep},
};

pub use super::rules::CheckEnd;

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
    // formal: core — Stop the page, skip a row, or retain, evict or rest a checked turn in order. | Tokio clock, HashMap and TurnChecks callbacks | One deadline for the page. A dropped check retains the reading, and the scan leaves behind only the counted prefix. Also decided by stale_turns::rules::left_behind and stale_turns::rules::check_rest. | stale_turns::rules::page_visit
    pub async fn page<C: TurnChecks>(
        &mut self,
        rows: &[Document],
        limits: VisitLimits,
        checks: &mut C,
    ) -> Result<usize, C::Error> {
        let stop = Instant::now() + limits.window;
        self.resting.retain(|_, until| {
            page_visit(VisitStep::RetainRest((*until).cmp(&Instant::now())))
                == VisitAction::KeepRest
        });
        let (mut visits, mut made) = (Vec::with_capacity(rows.len()), 0);
        for row in rows {
            if page_visit(VisitStep::BeforeRow {
                ready: checks.is_ready(),
                made,
                limit: limits.checks,
            }) != VisitAction::ReadClock
            {
                break;
            }
            if page_visit(VisitStep::AtDeadline(Instant::now().cmp(&stop))) != VisitAction::Choose {
                break;
            }
            let choice = checks.choose(row)?;
            if page_visit(VisitStep::Choice(choice.is_some())) != VisitAction::ReadPlan {
                visits.push(Visit::Passed);
                continue;
            }
            let (candidate, plan) = choice.expect("the visit rule selected a choice");
            let turn = candidate.turn();
            let plan_available = plan.is_some();
            if page_visit(VisitStep::Plan {
                available: plan_available,
                resting: plan_available && self.resting.contains_key(&candidate),
            }) != VisitAction::Check
            {
                self.readings
                    .entry(turn)
                    .and_modify(|(_, seen)| *seen = true);
                visits.push(Visit::Passed);
                continue;
            }
            let plan = plan.expect("the visit rule selected a plan");
            // The reading stays in its place, so a check that is dropped loses no row.
            let (reading, seen) = self
                .readings
                .entry(turn.clone())
                .or_insert_with(|| (candidate.reading(), true));
            *seen = true;
            let end = checks.check(&candidate, plan, reading, stop).await;
            made += 1;
            match page_visit(VisitStep::Checked(end)) {
                VisitAction::Record { visit, evict: true } => {
                    visits.push(visit);
                    self.readings.remove(&turn);
                }
                VisitAction::Record {
                    visit,
                    evict: false,
                } => {
                    visits.push(visit);
                    if page_visit(VisitStep::Rest {
                        counted: left_behind(&visits),
                        visited: visits.len(),
                    }) == VisitAction::Rest
                    {
                        let rested = Instant::now() + limits.round * reading.rest();
                        self.resting.insert(candidate, rested);
                    }
                }
                _ => unreachable!("the visit rule records a completed check"),
            }
        }
        match page_visit(VisitStep::EndPage(&visits)) {
            VisitAction::Advance(behind) => Ok(behind),
            _ => unreachable!("the visit rule returns the counted prefix"),
        }
    }

    /// The scan starts again. A turn that it has not seen since its last start is no longer open here.
    // formal: no decision — Keep the readings of the turns that were seen, and start to count again.
    pub fn pass_ended(&mut self) {
        self.readings.retain(|_, (_, seen)| std::mem::take(seen));
    }
}
