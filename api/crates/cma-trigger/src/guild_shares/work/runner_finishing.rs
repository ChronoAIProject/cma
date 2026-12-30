//! Giving up work whose record has settled: deciding how, recording the
//! decision, and telling the workspace until it has it. And waiting out
//! the turn of work the workspace took back.
use super::{count, ending, key, GuildRunner, Next, PAUSE, WORKING};
use crate::guild_shares::{
    launch::{
        refusal, GuildLaunchOutcome, GuildLaunchStartError, GuildLaunchStopReason,
        GuildLaunchUseState,
    },
    work::{
        desk::{GuildEndAnswer, GuildEnding, GuildKeepAnswer},
        runs::{GuildRun, GuildRunChange, GuildRunEnd, GuildRunEnding},
        task::answer_kept,
        turns::{GuildTurnAnswer, GuildTurnLeft},
    },
    GuildShareError,
};
use std::time::Duration;

impl GuildRunner {
    async fn left(
        &self,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Option<GuildTurnLeft>, GuildShareError> {
        match outcome.record.turn_sequence {
            Some(turn) => {
                let left = self.turns.left(&outcome.record.agent_id, turn).await?;
                Ok(Some(left))
            }
            None => Ok(None),
        }
    }

    /// Decides how settled work is given up, and begins telling it.
    pub(super) async fn conclude(
        &self,
        run: &GuildRun,
        outcome: GuildLaunchOutcome,
    ) -> Result<Next, GuildShareError> {
        let left = self.left(&outcome).await?;
        if ending::awaits_count(run, &outcome, left.as_ref()) {
            return Ok(Next::Rest(PAUSE));
        }
        if let Some(question) = &run.question {
            return self.settle_question(run, &outcome, question, left).await;
        }
        let end = ending::decide(&outcome, left.as_ref(), run.halted);
        // Written before the ending is: taken up again, it is written
        // again, and the same work is counted once.
        if ending::cools(run, &outcome, end.as_ref()) {
            self.roster
                .cool(&run.share_id, &outcome.record.use_key)
                .await?;
            count("held", "cooling");
        } else if outcome.record.started_at.is_some() {
            // The Agent began this work, so whatever kept it from
            // beginning the work before has passed.
            self.roster.warmed(&run.share_id).await?;
        }
        match end {
            Some(end) => self.decided(run, end, left).await,
            // The workspace took the work back first and is told nothing.
            None => Ok(Next::Close("taken_back")),
        }
    }

    /// Records the ending, with whether the answer may leave, before the
    /// workspace is told any of it.
    pub(super) async fn decided(
        &self,
        run: &GuildRun,
        end: GuildRunEnd,
        left: Option<GuildTurnLeft>,
    ) -> Result<Next, GuildShareError> {
        let tokens = left.as_ref().and_then(|left| left.tokens);
        let (end, answer) = match (end, ending::owed(run.values.as_ref())) {
            // Done, and without a value the workspace takes no result
            // without. That is what it is told.
            (GuildRunEnd::Done { .. }, Some(owed)) => (owed, None),
            (GuildRunEnd::Done { .. }, None) => {
                let answer = match left.map(|left| left.answer) {
                    Some(GuildTurnAnswer::Whole(answer)) => self.screen.screened(&answer).await,
                    _ => None,
                };
                let withheld = answer.is_none();
                (GuildRunEnd::Done { withheld }, answer)
            }
            (end, _) => (end, None),
        };
        let ending = GuildRunEnding {
            key: key(),
            end,
            tokens,
        };
        let run = self.changed(run, GuildRunChange::Finishing(ending)).await?;
        self.finish(run, answer).await
    }

    /// Tells the workspace the ending the record holds, under the key it
    /// holds, until the workspace has it or has nobody left to hear it.
    /// Finished work it refuses for good is told another way before the
    /// record goes: see `ending::instead`.
    pub(super) async fn finish(
        &self,
        run: GuildRun,
        answer: Option<String>,
    ) -> Result<Next, GuildShareError> {
        let Some(ending) = run.ending.clone() else {
            return Ok(Next::Close("unreadable"));
        };
        // Do not renew forever if Guild accepts heartbeats but stops
        // answering the pause or the release that replaces it.
        let bounded = match &ending.end {
            GuildRunEnd::WaitingForAnswer { .. } => true,
            GuildRunEnd::GivenBack { why, .. } => {
                matches!(why.as_str(), ending::QUESTION_FAILED | ending::GRANT_ENDED)
            }
            _ => false,
        };
        if bounded && run.now >= run.held_until() {
            return Ok(Next::Close("over"));
        }
        let rekeyed = |end: GuildRunEnd| GuildRunEnding {
            key: key(),
            end,
            tokens: ending.tokens,
        };
        let Some(told) = self.wording(&run, &ending.end, answer).await? else {
            // The answer cannot leave as it was decided it would. Under a
            // new key the workspace is told where it is instead.
            let withheld = rekeyed(GuildRunEnd::Done { withheld: true });
            self.changed(&run, GuildRunChange::Finishing(withheld))
                .await?;
            return Ok(Next::Rest(Duration::ZERO));
        };
        let answer = self.desk.end(&run, &ending.key, &told, ending.tokens).await;
        match answer {
            GuildEndAnswer::Accepted => Ok(Next::Close(told.kind())),
            GuildEndAnswer::Over => Ok(Next::Close("over")),
            GuildEndAnswer::Refused | GuildEndAnswer::Unfinished | GuildEndAnswer::Unvalued => {
                count("refused", told.kind());
                let instead = match answer {
                    GuildEndAnswer::Unvalued => ending::unvalued(&ending.end, run.values.as_ref()),
                    _ => ending::instead(&ending.end, answer == GuildEndAnswer::Unfinished),
                };
                let Some(instead) = instead else {
                    return Ok(Next::Close("refused"));
                };
                // Said another way it is another telling. It is written
                // down under a new key before the workspace hears it.
                let instead = rekeyed(instead);
                self.changed(&run, GuildRunChange::Finishing(instead))
                    .await?;
                Ok(Next::Rest(Duration::ZERO))
            }
            GuildEndAnswer::KeyUsed => {
                let again = rekeyed(ending.end.clone());
                self.changed(&run, GuildRunChange::Finishing(again)).await?;
                Ok(Next::Rest(PAUSE))
            }
            GuildEndAnswer::Later(wait) => {
                // The workspace goes on hearing that the work is held
                // until it has the ending, or the work would be given to
                // someone else and done twice. A stopped workspace is
                // not told so: it would end the work without the ending.
                if !bounded && !run.halted && run.keep_due.is_some_and(|due| due <= run.now) {
                    match self.desk.keep(&run, WORKING).await {
                        GuildKeepAnswer::Kept => {
                            self.changed(&run, GuildRunChange::Kept).await?;
                        }
                        GuildKeepAnswer::Over => {
                            self.changed(&run, GuildRunChange::Unkept).await?;
                        }
                        GuildKeepAnswer::Later(_) => {}
                    }
                }
                Ok(Next::Unanswered(wait))
            }
        }
    }

    /// The ending in the words the workspace is told. `None` when the
    /// answer was to leave and can no longer be read and looked through.
    async fn wording(
        &self,
        run: &GuildRun,
        end: &GuildRunEnd,
        answer: Option<String>,
    ) -> Result<Option<GuildEnding>, GuildShareError> {
        // What the turn gave for the work's values leaves with its answer,
        // and with the words that stand in for an answer kept back.
        let values = run.values.as_ref().and_then(|values| values.taken.clone());
        Ok(Some(match end {
            GuildRunEnd::Done { withheld: true } => GuildEnding::Done {
                answer: ending::WITHHELD.to_owned(),
                values,
            },
            GuildRunEnd::Done { withheld: false } => {
                let answer = match answer {
                    Some(answer) => Some(answer),
                    None => self.answer(run).await?,
                };
                let Some(answer) = answer else {
                    return Ok(None);
                };
                GuildEnding::Done {
                    answer: answer_kept(&answer),
                    values,
                }
            }
            GuildRunEnd::GivenBack { why, counts } => GuildEnding::GivenBack {
                why: ending::said(why),
                counts: *counts,
            },
            GuildRunEnd::Failed { code, again } => GuildEnding::Failed {
                code: code.clone(),
                what: ending::said(code),
                again: *again,
            },
            GuildRunEnd::Waiting => GuildEnding::Waiting {
                why: ending::said(ending::APPROVAL_OVERDUE),
            },
            GuildRunEnd::WaitingForAnswer { ask_id } => GuildEnding::WaitingForAnswer {
                ask_id: ask_id.clone(),
            },
            GuildRunEnd::WaitingForWork => GuildEnding::WaitingForWork,
        }))
    }

    /// The turn's answer read again from the Agent's own record, with
    /// what looks like a credential taken out. The record only grows, so
    /// the answer is the one first read.
    async fn answer(&self, run: &GuildRun) -> Result<Option<String>, GuildShareError> {
        let Some(hold) = run.hold.as_ref() else {
            return Ok(None);
        };
        let Some(outcome) = self.outcome(run, hold).await? else {
            return Ok(None);
        };
        match self.left(&outcome).await?.map(|left| left.answer) {
            Some(GuildTurnAnswer::Whole(answer)) => Ok(self.screen.screened(&answer).await),
            _ => Ok(None),
        }
    }

    /// Waits until nothing of work the workspace took back can run any
    /// more. Until then the record stays, and the share asks for no other
    /// work. The workspace is told nothing of it, unless it is stopped
    /// and the turn finished by itself: a stopped workspace still takes
    /// that.
    pub(super) async fn lost(&self, run: &GuildRun) -> Result<Next, GuildShareError> {
        let Some(hold) = run.hold.clone() else {
            return Ok(Next::Close("unreadable"));
        };
        let Some(outcome) = self.outcome(run, &hold).await? else {
            // Nothing was put to the Agent. That is recorded, so that
            // nothing is put to it later under the same id.
            let declined = self
                .launches
                .decline(&run.share_id, &hold.run_id, refusal::NOT_TAKEN);
            return match declined.await {
                Ok(_) => Ok(Next::Rest(Duration::ZERO)),
                // Nothing can be put to the Agent of a share that is gone.
                Err(GuildLaunchStartError::ShareNotFound) => Ok(Next::Close("over")),
                Err(_) => Ok(Next::Rest(PAUSE)),
            };
        };
        if outcome.record.state.open() {
            if outcome.stop.is_none() {
                self.stop(run, &hold, GuildLaunchStopReason::Withdrawn)
                    .await?;
            }
            return Ok(Next::Rest(PAUSE));
        }
        if run.question.is_some() || outcome.record.state != GuildLaunchUseState::Ended {
            return Ok(Next::Close("over"));
        }
        let left = self.left(&outcome).await?;
        let end = match ending::decide(&outcome, left.as_ref(), false) {
            Some(end @ (GuildRunEnd::Done { .. } | GuildRunEnd::Failed { again: false, .. })) => {
                end
            }
            _ => return Ok(Next::Close("over")),
        };
        match self.desk.stopped(&run.guild_workspace_id).await {
            Some(true) => self.decided(run, end, left).await,
            Some(false) => Ok(Next::Close("over")),
            None => Ok(Next::Unanswered(None)),
        }
    }
}
