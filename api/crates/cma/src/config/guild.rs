//! What a deployment sets about its Agents' work for Guild workspaces:
//! launches under a grant, and the identity source's account events that
//! end grants.
use super::{guild_launch, identity_events};
use layer2_core::guild_shares::launch::GuildLaunchPolicy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuildConfig {
    pub launch: GuildLaunchPolicy,
    /// How long a turn begun under a launch grant may wait for one approval.
    pub launch_approval_wait: Option<std::time::Duration>,
    /// Whether the identity source's signed account events are taken and
    /// acted on. Their signing secret is not kept here.
    pub identity_events: bool,
}

pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    shares: bool,
) -> Result<GuildConfig, String> {
    let launch = guild_launch::from_lookup(lookup, shares)?;
    let launch_approval_wait = guild_launch::approval_wait(lookup, launch.enabled)?;
    let identity_events = identity_events::from_lookup(lookup, shares, launch.enabled)?;
    Ok(GuildConfig {
        launch,
        launch_approval_wait,
        identity_events,
    })
}
