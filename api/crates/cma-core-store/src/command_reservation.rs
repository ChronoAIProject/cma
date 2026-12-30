//! Shared preflight for the existing guarded command transaction.
use std::future::Future;

use layer2_core::sandbox::{
    agent_io::{AgentCommand, CommandLedgerError, CommandReservation, CommandReservationResult},
    Agent,
};

pub mod rules;
use rules::{Preflight, ReservationPath};

#[derive(Clone, Copy)]
pub enum ReservationGuard<'a> {
    Exact,
    Sandbox(u64),
    /// The one command a Guild launch grant admits, with the use to record.
    GuildLaunch(&'a layer2_core::guild_shares::launch::GuildLaunchAdmission),
    RetainedAppend(&'a Agent),
    Control {
        response_fence: &'a mongodb::bson::Document,
        binding: &'a layer2_core::sandbox::agent_io::TargetedControlBinding,
        cancel: Option<&'a mongodb::bson::Document>,
        replacement: Option<&'a CommandReservation>,
        queued: Option<&'a layer2_core::sandbox::agent_io::QueuedInterruptBinding>,
    },
}

// formal: core — Apply the proved checks in order and return the first refusal. | command_reservation::rules::preflight
pub fn execute_preflight<E>(mut check: impl FnMut(Preflight) -> Result<(), E>) -> Result<(), E> {
    let (first, second, last) = rules::preflight();
    check(first)?;
    check(second)?;
    check(last)
}

// formal: core — Use the existing domain validation in the ordered reservation checks. | command_reservation::rules::preflight
fn preflight(request: &CommandReservation) -> Result<(), CommandLedgerError> {
    execute_preflight(|step| match step {
        Preflight::RequireNonChannel => request.require_non_channel(),
        Preflight::Validate => request.validate(),
        Preflight::RequireCurrentAuthority => request.require_current_authority(),
    })
}

// formal: core — Only message transactions take the platform write guard. | command_reservation::rules::reservation_path
fn path(request: &CommandReservation) -> ReservationPath {
    rules::reservation_path(matches!(
        request.envelope.command,
        AgentCommand::Message { .. }
    ))
}

// formal: core — Refuse invalid requests before taking the platform guard or entering the transaction port. | command_reservation::rules::preflight | command_reservation::rules::reservation_path
pub async fn reserve_guarded<'guard, G, Lock, Retry>(
    request: &CommandReservation,
    guard: ReservationGuard<'guard>,
    lock_platform: impl FnOnce() -> Lock,
    reserve: impl FnOnce(ReservationGuard<'guard>) -> Retry,
) -> Result<CommandReservationResult, CommandLedgerError>
where
    Lock: Future<Output = Option<G>>,
    Retry: Future<Output = Result<CommandReservationResult, CommandLedgerError>>,
{
    preflight(request)?;
    // Period-row writers hold this guard through the retry loop.
    let _platform = match path(request) {
        ReservationPath::LockPlatformThenReserve => lock_platform().await,
        ReservationPath::Reserve => None,
    };
    reserve(guard).await
}

// formal: core — Notify only after the transaction returns a new admission. | command_reservation::rules::wake_for
pub fn should_notify(result: &Result<CommandReservationResult, CommandLedgerError>) -> bool {
    rules::wake_for(matches!(result, Ok(CommandReservationResult::Created(_))))
}
