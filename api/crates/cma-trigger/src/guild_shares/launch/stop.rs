//! Stopping the turn a use started, once its grant has ended or a stop is
//! recorded against the use. The grant's own authority reaches exactly one
//! turn this way: the one its own command began. An owner's turn is never
//! the target, and a grant still in force stops nothing by itself.
use super::{
    GuildLaunchEndReason, GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantState,
    GuildLaunchService, GuildLaunchUse, GuildLaunchUseState,
};
use crate::guild_shares::GuildShareError;
use crate::rules::{
    guild_retry_stop, guild_stop_refusal, GuildStopDisposition, GuildStopFailure, GuildStopReceipt,
};
use cma_conversation_service::agent_command_service::CommandAdmissionError;
use layer2_core::{
    resource_access::{AccessError, ResourceAccessError},
    sandbox::agent_io::{
        command_key_digest, AdmittedAgentCommand, AgentCommand, AgentResponseStatus,
        CommandAuthorizationError, CommandLedgerError, TargetedResponse,
    },
};

/// A request to stop that failed is made again for as long as the turn has
/// not ended, but ever less often: at most one in each window since the
/// turn was first to be stopped, the first window ten seconds long and each
/// next one twice as long as the one before. Thirty days on, at most eighteen
/// have been made.
///
/// Which window `now` falls in, counted from `since`. Both are stamps of
/// the store's clock.
fn stop_window(since: u64, now: &str) -> Option<u64> {
    Some(crate::rules::guild_stop_window(
        since,
        layer2_core::seconds_from_rfc3339(now)?,
    ))
}

/// Where the windows of one turn's stop requests are counted from: the end
/// of its grant or the stop recorded against its use, whichever the store's
/// clock stamped first. Neither stamp changes once written and the later
/// one cannot move the earlier, so a turn that is to be stopped for both
/// reasons keeps the windows, and with them the request keys, it had.
// Open proof obligation — guild_stop_origin proves the earliest recorded reason. The ordered RFC3339 parsing and propagation of malformed timestamps remain open.
fn stop_origin(ended_at: Option<&str>, marked_at: Option<&str>) -> Option<Option<u64>> {
    let seconds = |stamp: Option<&str>| match stamp {
        Some(stamp) => layer2_core::seconds_from_rfc3339(stamp).map(Some),
        None => Some(None),
    };
    let (ended, marked) = (seconds(ended_at)?, seconds(marked_at)?);
    Some(crate::rules::guild_stop_origin(ended, marked))
}

/// Since when this grant's end stops the turn it started. A grant that
/// merely used up its total lets its last turn finish.
fn stopping_since(grant: &GuildLaunchGrant) -> Option<&str> {
    crate::rules::guild_ended_stop_at(
        grant.state == GuildLaunchGrantState::Ended,
        grant.end.as_ref().map(|end| {
            (
                end.reason == GuildLaunchEndReason::Exhausted,
                end.at.as_str(),
            )
        }),
    )
}

impl GuildLaunchService {
    /// Since when the turn `started` began under `grant` is to be stopped,
    /// in seconds of the store's clock. `None` while nothing stops it.
    async fn stopped_since(
        &self,
        grant: &GuildLaunchGrant,
        started: &GuildLaunchUse,
    ) -> Result<Option<u64>, GuildShareError> {
        let mark = self.marks.get(&started.use_id).await?;
        let marked = mark.as_ref().and_then(|mark| mark.interrupting());
        stop_origin(stopping_since(grant), marked.map(|stop| stop.at.as_str()))
            .ok_or(GuildShareError::Unavailable)
    }

    /// Asks for the turn `started` began under `grant` to be interrupted,
    /// if the grant's end or a stop recorded against the use says so.
    /// Each window's request is one command, found again by its key, so two
    /// replicas asking, or one asking again after a crash, record it once.
    ///
    /// `true` when nothing is to be asked now: nothing stops the turn, a
    /// request is on its way or was delivered, this window's request was
    /// made, or the turn is no longer there to stop. `false` when the
    /// Agent's records moved while asking and a later round asks again.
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
        let Some(since) = self.stopped_since(grant, started).await? else {
            return Ok(true);
        };
        let window = stop_window(since, now).ok_or(GuildShareError::Unavailable)?;
        let scope = grant
            .command_authority()
            .idempotency_scope(&grant.agent_id, AgentCommand::Interrupt.kind());
        let key = |window: u64| format!("{}:{window}", started.use_id);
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
            let receipt = match asked.status {
                AgentResponseStatus::Queued
                | AgentResponseStatus::InProgress
                | AgentResponseStatus::WaitingAction => GuildStopReceipt::InFlight,
                AgentResponseStatus::Completed => GuildStopReceipt::Delivered,
                AgentResponseStatus::Failed | AgentResponseStatus::Cancelled => {
                    GuildStopReceipt::Lost
                }
            };
            if !guild_retry_stop(receipt, asked_in, window) {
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
    /// of its uses started, made because the grant ended or because a stop
    /// is recorded against that use. Neither the launch switch nor a limit
    /// is consulted: work that began must stay stoppable.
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
        if !grant.interrupts(envelope) {
            return Err(Revoked);
        }
        let open = self
            .uses
            .open(&grant.share_id)
            .await
            .map_err(|_| Unavailable)?;
        let own = open.filter(|open| {
            crate::rules::guild_stop_target(
                grant.grant_id.as_str(),
                open.grant_id.as_ref().map(GuildLaunchGrantId::as_str),
                open.state == GuildLaunchUseState::Started,
                open.turn_sequence,
                command.target_turn,
            )
        });
        let Some(own) = own else {
            return Err(Revoked);
        };
        match self.stopped_since(&grant, &own).await {
            Ok(Some(_)) => Ok(grant),
            Ok(None) => Err(Revoked),
            Err(_) => Err(Unavailable),
        }
    }
}

/// What a refused request to stop means for the round that made it.
fn stop_refused(error: CommandAdmissionError) -> Result<bool, GuildShareError> {
    use CommandLedgerError as Ledger;
    use GuildStopFailure as Failure;
    let failure = match error {
        CommandAdmissionError::Ledger(error) => match error {
            Ledger::NotAdmissible => Failure::LedgerNotAdmissible,
            Ledger::NotFound => Failure::LedgerNotFound,
            Ledger::StaleClaim => Failure::LedgerStaleClaim,
            Ledger::IdempotencyConflict => Failure::LedgerIdempotencyConflict,
            Ledger::Unavailable => Failure::LedgerUnavailable,
            Ledger::Corrupt => Failure::LedgerCorrupt,
            Ledger::Budget(_) => Failure::LedgerBudget,
            Ledger::OwnerBudgetExhausted { .. } => Failure::LedgerOwnerBudgetExhausted,
            Ledger::AdmissionPaused => Failure::LedgerAdmissionPaused,
            Ledger::SessionCapacityUnavailable => Failure::LedgerSessionCapacityUnavailable,
            Ledger::ApprovalRequiresExternalCaller => Failure::LedgerApprovalRequiresExternalCaller,
            Ledger::Invalid => Failure::LedgerInvalid,
            Ledger::Conflict => Failure::LedgerConflict,
            Ledger::ControlBusy => Failure::LedgerControlBusy,
            Ledger::KnownAborted => Failure::LedgerKnownAborted,
            Ledger::QueueFull => Failure::LedgerQueueFull,
        },
        CommandAdmissionError::Access(error) => match error {
            ResourceAccessError::AccountDeletionInProgress => Failure::AccountDeletionInProgress,
            ResourceAccessError::OwnerAgentSandboxMissing => Failure::OwnerAgentSandboxMissing,
            ResourceAccessError::Access(error) => match error {
                AccessError::NotFound => Failure::AccessNotFound,
                AccessError::Forbidden => Failure::AccessForbidden,
                AccessError::RevalidationRequired => Failure::AccessRevalidationRequired,
                AccessError::UnsafeInteractiveShare => Failure::AccessUnsafeInteractiveShare,
            },
            ResourceAccessError::Store(_) => Failure::AccessStore,
            ResourceAccessError::Membership(_) => Failure::AccessMembership,
        },
        CommandAdmissionError::Authority(_) => Failure::Authority,
        CommandAdmissionError::Input(_) => Failure::Input,
        CommandAdmissionError::ModelMismatch => Failure::ModelMismatch,
    };
    match guild_stop_refusal(failure) {
        GuildStopDisposition::Settled => Ok(true),
        GuildStopDisposition::Retry => Ok(false),
        GuildStopDisposition::Unavailable => Err(GuildShareError::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::{stop_origin, stop_window};

    #[test]
    fn stop_refusals_preserve_the_ledger_and_authority_results() {
        use super::{
            stop_refused, AccessError, CommandAdmissionError as Admission,
            CommandAuthorizationError, CommandLedgerError as Ledger, GuildShareError,
            ResourceAccessError,
        };
        use layer2_core::{
            budget::BudgetError,
            resource_access::{MembershipError, ResourceAccessStoreError},
            sandbox::AgentOperationError,
        };

        for error in [
            Ledger::NotAdmissible,
            Ledger::NotFound,
            Ledger::StaleClaim,
            Ledger::IdempotencyConflict,
        ] {
            assert_eq!(stop_refused(Admission::Ledger(error)), Ok(true));
        }
        for error in [Ledger::Unavailable, Ledger::Corrupt] {
            assert_eq!(
                stop_refused(Admission::Ledger(error)),
                Err(GuildShareError::Unavailable)
            );
        }
        for error in [
            Ledger::Budget(BudgetError::OwnerExhausted),
            Ledger::OwnerBudgetExhausted { reset_at: 12 },
            Ledger::AdmissionPaused,
            Ledger::SessionCapacityUnavailable,
            Ledger::ApprovalRequiresExternalCaller,
            Ledger::Invalid,
            Ledger::Conflict,
            Ledger::ControlBusy,
            Ledger::KnownAborted,
            Ledger::QueueFull,
        ] {
            assert_eq!(stop_refused(Admission::Ledger(error)), Ok(false));
        }
        for error in [
            ResourceAccessError::AccountDeletionInProgress,
            ResourceAccessError::Access(AccessError::NotFound),
        ] {
            assert_eq!(stop_refused(Admission::Access(error)), Ok(true));
        }
        for error in [
            ResourceAccessError::OwnerAgentSandboxMissing,
            ResourceAccessError::Access(AccessError::Forbidden),
            ResourceAccessError::Access(AccessError::RevalidationRequired),
            ResourceAccessError::Access(AccessError::UnsafeInteractiveShare),
            ResourceAccessError::Store(ResourceAccessStoreError::Unavailable),
            ResourceAccessError::Membership(MembershipError::NotMember),
        ] {
            assert_eq!(
                stop_refused(Admission::Access(error)),
                Err(GuildShareError::Unavailable)
            );
        }
        for error in [
            CommandAuthorizationError::RenewalRequired,
            CommandAuthorizationError::Revoked,
            CommandAuthorizationError::Unavailable,
        ] {
            assert_eq!(
                stop_refused(Admission::Authority(error)),
                Err(GuildShareError::Unavailable)
            );
        }
        assert_eq!(
            stop_refused(Admission::Input(AgentOperationError::NoActiveTurn)),
            Ok(false)
        );
        assert_eq!(stop_refused(Admission::ModelMismatch), Ok(false));
    }

    #[test]
    fn the_windows_of_a_turn_stopped_for_two_reasons_have_one_origin() {
        let at = |stamp| layer2_core::seconds_from_rfc3339(stamp);
        let (early, late) = ("2026-12-24T10:00:00Z", "2026-12-24T10:20:00Z");
        assert_eq!(stop_origin(None, None), Some(None));
        assert_eq!(stop_origin(Some(early), None), Some(at(early)));
        assert_eq!(stop_origin(None, Some(late)), Some(at(late)));
        // Whichever came second leaves the origin where the first put it.
        assert_eq!(stop_origin(Some(late), Some(early)), Some(at(early)));
        assert_eq!(stop_origin(Some(early), Some(late)), Some(at(early)));
        // A stamp that cannot be read is no answer, not an absent reason.
        assert_eq!(stop_origin(Some("not a time"), Some(early)), None);
        assert_eq!(stop_origin(Some(early), Some("not a time")), None);
    }

    #[test]
    fn a_stop_is_asked_again_in_windows_that_double() {
        let ended = layer2_core::seconds_from_rfc3339("2026-12-24T10:00:00Z").unwrap();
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
