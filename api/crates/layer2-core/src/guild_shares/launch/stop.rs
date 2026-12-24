//! Stopping the turn a use started, once its grant has ended. The grant's
//! own authority reaches exactly one turn this way: the one its own command
//! began. An owner's turn is never the target, and a grant still in force
//! stops nothing.
use super::{
    GuildLaunchEndReason, GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantState,
    GuildLaunchService, GuildLaunchUse, GuildLaunchUseState,
};
use crate::{
    guild_shares::GuildShareError,
    resource_access::{AccessError, ResourceAccessError},
    sandbox::agent_io::{
        command_key_digest, AdmittedAgentCommand, AgentCommand, AgentCommandEnvelope,
        AgentResponseStatus, CommandAdmissionError, CommandAuthorizationError, CommandLedgerError,
        TargetedResponse,
    },
};

/// A request to stop that failed is made again for as long as the turn has
/// not ended, but ever less often: at most one in each window since the
/// grant ended, the first window this long and each next one twice as long
/// as the one before. Thirty days after its end a grant has made at most
/// eighteen.
const FIRST_STOP_WINDOW_SECONDS: u64 = 10;

/// Which window `now` falls in, counted from `ended_at`. Both are stamps of
/// the store's clock.
fn stop_window(ended_at: &str, now: &str) -> Option<u32> {
    let ended = crate::seconds_from_rfc3339(ended_at)?;
    let elapsed = crate::seconds_from_rfc3339(now)?.saturating_sub(ended);
    Some((elapsed / FIRST_STOP_WINDOW_SECONDS + 1).ilog2())
}

impl GuildLaunchGrant {
    /// Whether `envelope` is this grant's own request to interrupt a turn.
    /// Only an ended grant makes one, and one that merely used up its total
    /// lets its last turn finish.
    pub fn stops(&self, envelope: &AgentCommandEnvelope) -> bool {
        self.state == GuildLaunchGrantState::Ended
            && self
                .end
                .as_ref()
                .is_some_and(|end| end.reason != GuildLaunchEndReason::Exhausted)
            && self.speaks_in(envelope)
            && envelope.command == AgentCommand::Interrupt
    }
}

impl GuildLaunchService {
    /// Asks for the turn `started` began under `grant` to be interrupted.
    /// Each window's request is one command, found again by its key, so two
    /// replicas asking, or one asking again after a crash, record it once.
    ///
    /// `true` when nothing is to be asked now: a request is on its way or
    /// was delivered, this window's request was made, or the turn is no
    /// longer there to stop. `false` when the Agent's records moved while
    /// asking and a later round asks again.
    pub(super) async fn stop(
        &self,
        grant: &GuildLaunchGrant,
        started: &GuildLaunchUse,
        now: &str,
    ) -> Result<bool, GuildShareError> {
        let (Some(response_id), Some(turn_sequence)) =
            (started.response_id.clone(), started.turn_sequence)
        else {
            return Ok(true);
        };
        let window = grant
            .end
            .as_ref()
            .and_then(|end| stop_window(&end.at, now))
            .ok_or(GuildShareError::Unavailable)?;
        let scope = grant
            .command_authority()
            .idempotency_scope(&grant.agent_id, AgentCommand::Interrupt.kind());
        let key = |window: u32| format!("{}:{window}", started.use_id);
        // The newest request says what to do. One on its way or delivered
        // needs no other: only the turn's own end says that it has stopped.
        // One that failed is made again, in a later window than its own.
        for asked_in in (0..=window).rev() {
            let digest =
                command_key_digest(&key(asked_in)).map_err(|_| GuildShareError::Unavailable)?;
            let asked = self
                .ledger
                .get_admitted_command(&scope, &digest)
                .await
                .map_err(|_| GuildShareError::Unavailable)?;
            let Some(asked) = asked else { continue };
            if asked_in == window
                || !asked.status.is_terminal()
                || asked.status == AgentResponseStatus::Completed
            {
                return Ok(true);
            }
            break;
        }
        let target = TargetedResponse {
            response_id,
            turn_sequence,
        };
        match self
            .commands
            .stop_guild_launch(grant, target, &key(window))
            .await
        {
            Ok(()) => Ok(true),
            Err(error) => stop_refused(error),
        }
    }

    /// Whether `command` is a grant's own request to interrupt the turn one
    /// of its uses started. Neither the launch switch nor a limit is
    /// consulted: work that began must stay stoppable.
    pub(super) async fn stopping(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<GuildLaunchGrant, CommandAuthorizationError> {
        use CommandAuthorizationError::{Revoked, Unavailable};
        let envelope = &command.receipt.envelope;
        let id = envelope.guild_launch_grant().ok_or(Revoked)?;
        let grant = self
            .grants
            .get(&GuildLaunchGrantId(id.to_owned()))
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Revoked)?;
        if !grant.stops(envelope) {
            return Err(Revoked);
        }
        let open = self
            .uses
            .open(&grant.share_id)
            .await
            .map_err(|_| Unavailable)?;
        let own = open.is_some_and(|open| {
            open.grant_id.as_ref() == Some(&grant.grant_id)
                && open.state == GuildLaunchUseState::Started
                && open.turn_sequence.is_some()
                && open.turn_sequence == command.target_turn
        });
        if own {
            Ok(grant)
        } else {
            Err(Revoked)
        }
    }
}

/// What a refused request to stop means for the round that made it.
fn stop_refused(error: CommandAdmissionError) -> Result<bool, GuildShareError> {
    use CommandLedgerError as Ledger;
    match error {
        // The turn is no longer the Agent's running turn, the Agent is
        // gone, or its account is being erased: nothing is left to ask.
        CommandAdmissionError::Ledger(
            Ledger::NotAdmissible | Ledger::NotFound | Ledger::StaleClaim,
        )
        | CommandAdmissionError::Access(
            ResourceAccessError::AccountDeletionInProgress
            | ResourceAccessError::Access(AccessError::NotFound),
        ) => Ok(true),
        // Another replica recorded this very request from its own reading.
        CommandAdmissionError::Ledger(Ledger::IdempotencyConflict) => Ok(true),
        CommandAdmissionError::Ledger(Ledger::Unavailable | Ledger::Corrupt)
        | CommandAdmissionError::Access(_)
        | CommandAdmissionError::Authority(_) => Err(GuildShareError::Unavailable),
        // The Agent moved between reading it and writing: ask again.
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::stop_window;

    #[test]
    fn a_stop_is_asked_again_in_windows_that_double() {
        let ended = "2026-12-24T10:00:00Z";
        let window = |now| stop_window(ended, now);
        assert_eq!(window("2026-12-24T10:00:00Z"), Some(0));
        assert_eq!(window("2026-12-24T10:00:09Z"), Some(0));
        assert_eq!(window("2026-12-24T10:00:10Z"), Some(1));
        assert_eq!(window("2026-12-24T10:00:29Z"), Some(1));
        assert_eq!(window("2026-12-24T10:00:30Z"), Some(2));
        assert_eq!(window("2026-12-24T10:01:09Z"), Some(2));
        assert_eq!(window("2026-12-24T10:01:10Z"), Some(3));
        // Thirty days on, the eighteenth window.
        assert_eq!(window("2027-01-23T10:00:00Z"), Some(17));
        // A clock read before the end is the first window, not an error.
        assert_eq!(window("2026-12-24T09:59:00Z"), Some(0));
        assert_eq!(window("not a time"), None);
    }
}
