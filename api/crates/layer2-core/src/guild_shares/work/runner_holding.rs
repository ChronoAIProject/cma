//! Keeping work held while it waits or runs, and stopping it when the
//! workspace no longer counts it as held or could not be told in time.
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

impl GuildRunner {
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
        if run.keep_due.is_some_and(|due| due <= run.now) {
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
