//! Keeping work held while it waits or runs, and stopping it when the
//! workspace no longer counts it as held, could not be told in time, or
//! was stopped by those who run its service, or when the Agent's own
//! work keeps it from starting.
//!
//! A stopped workspace ends work the moment it is told that the work is
//! still held, before what the work used is known. So it is not told
//! that. The turn is stopped first, and the work is then given back with
//! what it used, or handed in if the turn had finished by itself.
use super::{count, last_moment, GuildRunner, Next, PAUSE, QUEUED, WORKING};
use crate::guild_shares::{
    launch::{GuildLaunchOutcome, GuildLaunchStopReason, GuildLaunchUseState},
    work::{
        desk::GuildKeepAnswer,
        runs::{GuildRun, GuildRunChange, GuildRunHold},
    },
    GuildShareError,
};
use std::time::Duration;

/// How long work may wait behind another turn of its Agent. The Agent
/// was free when the work was asked for, so its owner has taken it up
/// since, and the workspace gives the work to someone else sooner than
/// it would hear from this side again.
const HELD_UP_SECONDS: u64 = 60;

impl GuildRunner {
    /// The share holds no work any more. What its workspace is told of
    /// it is worked out anew, since its starts for the day may be used
    /// up. If it held work the workspace gave, the workspace's open work
    /// is looked for, since the share can take some again. Neither is
    /// owed: both come round by themselves.
    pub(super) async fn freed(&self, run: &GuildRun) {
        let _ = self.roster.hasten(&run.share_id).await;
        if run.hold.is_some() {
            let _ = self.roster.look(&run.guild_workspace_id).await;
        }
    }

    /// Stops work whose workspace was stopped, and waits for it to stop.
    pub(super) async fn halt(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Next, GuildShareError> {
        let asked = outcome.stop.as_ref();
        if asked.is_none_or(|stop| !stop.reason.interrupts()) {
            self.stop(run, hold, GuildLaunchStopReason::Withdrawn)
                .await?;
            count("held", "halted");
        }
        Ok(Next::Rest(PAUSE))
    }

    /// The workspace no longer counts the work as held. The record stays
    /// until nothing of the work can run any more.
    pub(super) async fn gone(&self, run: &GuildRun) -> Result<Next, GuildShareError> {
        self.changed(run, GuildRunChange::Lost).await?;
        count("held", "lost");
        Ok(Next::Rest(Duration::ZERO))
    }

    /// Tells the workspace that the work is still held, when that is due,
    /// and gives `next`: what could not be done yet is done in a later
    /// round, and the work stays held meanwhile.
    pub(super) async fn holding(
        &self,
        run: &GuildRun,
        progress: &'static str,
        next: Next,
    ) -> Result<Next, GuildShareError> {
        if !run.halted && run.keep_due.is_some_and(|due| due <= run.now) {
            match self.desk.keep(run, progress).await {
                GuildKeepAnswer::Kept => {
                    self.changed(run, GuildRunChange::Kept).await?;
                }
                GuildKeepAnswer::Over => return self.gone(run).await,
                GuildKeepAnswer::Later(_) => {}
            }
        }
        Ok(next)
    }

    /// Tells the workspace that work is still held while its command
    /// waits or its turn runs, and stops the work when the workspace no
    /// longer counts it as held, or was not reached until shortly before
    /// it stops waiting.
    pub(super) async fn watch(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Next, GuildShareError> {
        if run
            .question
            .as_ref()
            .is_some_and(|q| run.now >= q.renew_until)
        {
            // A request to wait must never let a stuck Agent keep the
            // ticket indefinitely. Stop ahead of the last confirmed lease.
            if run.now >= last_moment(run) {
                self.unreachable(run, hold, outcome).await?;
            }
            return Ok(Next::Rest(PAUSE));
        }
        if outcome.held_up && outcome.stop.is_none() {
            let admitted = layer2_core::seconds_from_rfc3339(&outcome.record.admitted_at);
            if admitted.is_some_and(|at| run.now >= at + HELD_UP_SECONDS) {
                // The command is refused where it waits. Had it begun its
                // turn in the meantime, the turn is left to run.
                self.stop(run, hold, GuildLaunchStopReason::Unstarted)
                    .await?;
                count("held", "held_up");
            }
        }
        if run.keep_due.is_none_or(|due| due > run.now) {
            return Ok(Next::Rest(PAUSE));
        }
        // From here on the stop is asked for. The workspace still waits,
        // so nothing is done for the work any more by the time it gives
        // the work to someone else.
        let late = run.now >= last_moment(run);
        if late && run.attempts > 0 {
            // It was tried since it last answered, and did not answer.
            // Another try may take long to fail, and the stop does not
            // wait for it.
            self.unreachable(run, hold, outcome).await?;
            return Ok(Next::Rest(PAUSE));
        }
        let progress = match outcome.record.state {
            GuildLaunchUseState::Started => WORKING,
            _ => QUEUED,
        };
        match self.desk.keep(run, progress).await {
            GuildKeepAnswer::Kept => {
                self.changed(run, GuildRunChange::Kept).await?;
                Ok(Next::Rest(PAUSE))
            }
            GuildKeepAnswer::Over => {
                self.stop(run, hold, GuildLaunchStopReason::Withdrawn)
                    .await?;
                self.gone(run).await
            }
            GuildKeepAnswer::Later(wait) => {
                if late {
                    // No round tried it for that long, so it was tried
                    // once before the work is stopped. Whatever wait
                    // the workspace asked for, the work is looked at
                    // again soon: until it has stopped it is only
                    // read, and the workspace is not asked.
                    self.unreachable(run, hold, outcome).await?;
                    return Ok(Next::Unanswered(Some(PAUSE)));
                }
                Ok(Next::Unanswered(wait))
            }
        }
    }

    /// Asks once for work the workspace could not be told of to stop.
    async fn unreachable(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        outcome: &GuildLaunchOutcome,
    ) -> Result<(), GuildShareError> {
        if outcome.stop.is_none() {
            self.stop(run, hold, GuildLaunchStopReason::Unreachable)
                .await?;
            count("held", "unreachable");
        }
        Ok(())
    }

    pub(super) async fn stop(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        reason: GuildLaunchStopReason,
    ) -> Result<(), GuildShareError> {
        let asked = self
            .launches
            .request_stop(&run.share_id, &hold.run_id, reason);
        asked.await.map_err(|_| GuildShareError::Unavailable)
    }
}
