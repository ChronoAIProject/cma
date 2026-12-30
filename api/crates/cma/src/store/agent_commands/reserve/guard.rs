use layer2_core::sandbox::{agent_io::CommandReservation, Agent};

#[derive(Clone, Copy)]
pub(in crate::store::agent_commands) enum ReservationGuard<'a> {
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
