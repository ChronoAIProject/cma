//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(super) fn projection(bot: &Bot) -> WorkerProjection<'_> {
    WorkerProjection {
        name: &bot.request.name,
        owner: &bot.owner,
        provider: &bot.provider,
        profiles: &bot.profiles,
    }
}

pub(in super::super) fn snapshot(bot: &Bot) -> Result<Value, BotError> {
    if let Some(pin) = &bot.profiles.event_worker_profile {
        return Ok(pin.snapshot.clone());
    }
    projection::snapshot_for_owner(&projection(bot), &bot.resource_owner())
}
