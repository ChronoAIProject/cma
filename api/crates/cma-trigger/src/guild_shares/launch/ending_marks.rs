//! What the rounds do about the records against a use that has not
//! settled: the stop that is asked for while its grant stands, and the wait
//! of its turn for an approval.
use super::{unknown, GuildLaunchEnding};
use crate::guild_shares::{
    launch::{GuildLaunchUse, GuildLaunchUseState},
    GuildShareError,
};
use crate::rules::{
    guild_approval_overdue, guild_approval_wait, guild_marked_turn_action, GuildApprovalWait,
    GuildMarkedTurnAction,
};

impl GuildLaunchEnding {
    /// Does what the records against an unsettled use ask for, whether or
    /// not its grant stands. A stop refuses the command that still waits;
    /// once the turn has begun it interrupts that turn, unless it is one
    /// that leaves a begun turn alone, which is then removed. A turn that
    /// is not being stopped has its wait for an approval timed.
    pub(super) async fn heed(
        &self,
        open: GuildLaunchUse,
        now: &str,
    ) -> Result<(), GuildShareError> {
        let marks = &self.launches.marks;
        let mark = marks.get(&open.use_id).await?;
        let stop = mark.as_ref().and_then(|mark| mark.stop.as_ref());
        match guild_marked_turn_action(
            open.state == GuildLaunchUseState::Admitted,
            stop.map(|stop| stop.reason.interrupts()),
        ) {
            GuildMarkedTurnAction::Wait => return Ok(()),
            GuildMarkedTurnAction::RefuseWaiting => {
                self.refuse_waiting(&open).await?;
                self.launches.settle(open, now).await.map_err(unknown)?;
                return Ok(());
            }
            GuildMarkedTurnAction::Interrupt => return self.interrupt(&open, now).await,
            GuildMarkedTurnAction::LiftAndTime => {
                let stop = stop.expect("a lifted stop was observed");
                marks.lift(&open.use_id, stop).await?;
            }
            GuildMarkedTurnAction::Time => {}
        }
        let since = mark.as_ref().and_then(|mark| mark.waiting_since.as_deref());
        self.time(&open, since, now).await
    }

    /// Follows the wait of the turn `open` began for one approval. `since`
    /// is when the wait recorded for it began. A wait is recorded when the
    /// turn is first seen waiting and removed when it is seen not to, and
    /// taking an answer removes it too, so each approval is timed from its
    /// own beginning. One that lasts longer than a launch may wait is
    /// recorded as a stop and the turn interrupted.
    async fn time(
        &self,
        open: &GuildLaunchUse,
        since: Option<&str>,
        now: &str,
    ) -> Result<(), GuildShareError> {
        let Some(limit) = self.approval_wait else {
            return Ok(());
        };
        let launches = &self.launches;
        let facts = launches.shares.agent_facts(&open.agent_id).await?;
        match guild_approval_wait(
            open.turn_sequence,
            facts.and_then(|facts| facts.awaiting_approval),
            since,
        ) {
            GuildApprovalWait::Record => launches.marks.wait(open).await,
            GuildApprovalWait::Resume(since) => launches.marks.resume(&open.use_id, since).await,
            GuildApprovalWait::Check(since) => {
                let seconds = layer2_core::seconds_from_rfc3339;
                let (now_seconds, since_seconds) = seconds(now)
                    .zip(seconds(since))
                    .ok_or(GuildShareError::Unavailable)?;
                if guild_approval_overdue(now_seconds, since_seconds, limit.as_secs())
                    && launches.marks.overdue(&open.use_id, since).await?
                {
                    self.interrupt(open, now).await?;
                }
                Ok(())
            }
            GuildApprovalWait::Ignore => Ok(()),
        }
    }

    /// Asks for the turn `open` began to be interrupted, for the stop
    /// recorded against it.
    async fn interrupt(&self, open: &GuildLaunchUse, now: &str) -> Result<(), GuildShareError> {
        let launches = &self.launches;
        let Some(id) = &open.grant_id else {
            return Ok(());
        };
        let grant = launches.grants.get(id).await?;
        let grant = grant.ok_or(GuildShareError::Unavailable)?;
        launches.stop(&grant, open, now).await.map(drop)
    }
}
