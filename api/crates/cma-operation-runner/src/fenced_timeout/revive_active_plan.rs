//! Compose the Active Revive publication from the original model results.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_active_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveActivePlan<Parent, Agents, Events> {
    pub parent: Parent,
    pub agents: Agents,
    pub events: Events,
}

// Rule — Refuse the original source, Agent, lease or parent failure first; publish exactly the accepted parent, Agents and renewal-dependent events.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_active_questions(image, prepare_agents, active_lease, prepare_parent, ordered_events),
    ensures prepare_revive_active_plan_rule(image, conflict, prepare_agents, active_lease, prepare_parent, ordered_events, &result),
))]
pub fn prepare_revive_active_plan<Image, Agents, Lease, Parent, Events, Error>(
    image: Option<Image>,
    conflict: Error,
    prepare_agents: impl FnOnce(()) -> Result<Agents, Error>,
    active_lease: impl FnOnce(()) -> Option<Lease>,
    prepare_parent: impl FnOnce((Image, Lease)) -> Result<(Parent, Option<u64>), Error>,
    ordered_events: impl FnOnce((&Agents, Option<u64>)) -> Events,
) -> Result<ReviveActivePlan<Parent, Agents, Events>, Error> {
    let Some(image) = image else {
        return Err(conflict);
    };
    let agents = prepare_agents(())?;
    let Some(lease) = active_lease(()) else {
        return Err(conflict);
    };
    let (parent, renewal) = prepare_parent((image, lease))?;
    let events = ordered_events((&agents, renewal));
    Ok(ReviveActivePlan { parent, agents, events })
}
