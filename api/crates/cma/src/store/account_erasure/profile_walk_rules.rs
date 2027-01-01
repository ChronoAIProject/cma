//! Follow owned Profile revision pins in the original last-in, first-out order.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_walk_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileWalkOwner {
    InvalidKey,
    Missing,
    Owned,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfileWalkNode {
    pub seed: bool,
    pub owner: ProfileWalkOwner,
    pub children: Option<Vec<usize>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileWalkFault {
    InvalidPin,
    MissingOwner,
    MissingRevision(usize),
    InvalidGraph,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfileWalk {
    pub discovered: Vec<bool>,
    pub fault: Option<ProfileWalkFault>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfilePinParent<'a> {
    InvalidKey,
    MissingOwner,
    Owned {
        id: &'a str,
        subject: &'a str,
        kind: u8,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfileWalkPin<'a> {
    pub key: &'a str,
    pub parent: ProfilePinParent<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedProfilePins<'a> {
    pub revisions: Vec<&'a str>,
    pub owners: Vec<(&'a str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(roots =>
    ensures profile_retained_roots_rule(observed@, roots@),
))]
pub fn profile_retained_roots<'a>(observed: &[(&'a str, bool)]) -> Vec<&'a str> {
    let mut roots = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), roots@ == profile_owned_root_prefix(observed@, index as nat),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let (pin, owned) = observed[index];
        if owned {
            roots.push(pin);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(profile_owned_root_prefix, 2); }
        index += 1;
    }
    roots
}

/// Retain all discovered nodes, including children queued before the first failed revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_walk_rule(nodes@, result),
))]
pub fn walk_profile_graph(nodes: &[ProfileWalkNode]) -> ProfileWalk {
    let mut seen = Vec::with_capacity(nodes.len());
    let mut pending = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= nodes.len(), seen.len() == index,
            seen@ == profile_seed_flags(nodes@, index as nat),
            pending@ == profile_seed_pending(nodes@, index as nat),
            pending.len() == profile_seen_total(seen@),
        decreases nodes.len() - index,
    ))]
    while index < nodes.len() {
        let seed = nodes[index].seed;
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost previous_flags = seen@; }
        seen.push(seed);
        if seed {
            pending.push(index);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(profile_seed_flags, 2);
            reveal_with_fuel(profile_seed_pending, 2);
            reveal_with_fuel(profile_seen_total, 2);
            assert(seen@.drop_last() =~= previous_flags);
        }
        index += 1;
    }

    let mut steps = 0;
    let mut fault = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant steps <= nodes.len(), seen.len() == nodes.len(),
            steps + pending.len() == profile_seen_total(seen@),
            seen@ == profile_walk_after(nodes@, steps as nat).seen,
            pending@ == profile_walk_after(nodes@, steps as nat).pending,
            fault == profile_walk_after(nodes@, steps as nat).fault,
        decreases nodes.len() - steps,
    ))]
    while steps < nodes.len() && !pending.is_empty() && fault.is_none() {
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost before = profile_walk_after(nodes@, steps as nat); }
        let Some(pin) = pending.pop() else {
            return ProfileWalk {
                discovered: seen,
                fault: Some(ProfileWalkFault::InvalidGraph),
            };
        };
        let children = if pin >= nodes.len() {
            fault = Some(ProfileWalkFault::InvalidGraph);
            None
        } else {
            match nodes[pin].owner {
                ProfileWalkOwner::InvalidKey => {
                    fault = Some(ProfileWalkFault::InvalidPin);
                    None
                }
                ProfileWalkOwner::Missing => {
                    fault = Some(ProfileWalkFault::MissingOwner);
                    None
                }
                ProfileWalkOwner::Owned => match &nodes[pin].children {
                    Some(children) => Some(children),
                    None => {
                        fault = Some(ProfileWalkFault::MissingRevision(pin));
                        None
                    }
                },
            }
        };
        if let Some(children) = children {
            #[cfg(verus_keep_ghost)]
            proof_decl! { let ghost initial = profile_pop_pin(before); }
            let mut child_index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant child_index <= children.len(), seen.len() == nodes.len(),
                    steps + 1 + pending.len() == profile_seen_total(seen@),
                    seen@ == profile_walk_children(nodes@, children@, child_index as nat, initial).seen,
                    pending@ == profile_walk_children(nodes@, children@, child_index as nat, initial).pending,
                    fault == profile_walk_children(nodes@, children@, child_index as nat, initial).fault,
                decreases children.len() - child_index,
            ))]
            while child_index < children.len() {
                let child = children[child_index];
                #[cfg(verus_keep_ghost)]
                proof_decl! {
                    let ghost prior = profile_walk_children(nodes@, children@, child_index as nat, initial);
                }
                if fault.is_none() {
                    if child >= nodes.len() {
                        fault = Some(ProfileWalkFault::InvalidGraph);
                    } else if matches!(nodes[child].owner, ProfileWalkOwner::Owned) && !seen[child]
                    {
                        #[cfg(verus_keep_ghost)]
                        proof! { profile_new_pin_adds_one(seen@, child as int); }
                        seen[child] = true;
                        pending.push(child);
                    }
                }
                #[cfg(verus_keep_ghost)]
                proof! {
                    let next = profile_walk_child(nodes@, child, prior);
                    assert(profile_walk_children(nodes@, children@, (child_index + 1) as nat, initial) == next) by {
                        reveal_with_fuel(profile_walk_children, 2);
                    }
                    assert(seen@ == next.seen);
                    assert(pending@ == next.pending);
                }
                child_index += 1;
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(profile_walk_after, 2); }
        steps += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        profile_seen_total_fits(seen@);
        assert(fault.is_some() || pending@.len() == 0);
        if steps < nodes.len() {
            profile_walk_stays_stopped(nodes@, steps as nat, nodes@.len());
        }
    }
    ProfileWalk {
        discovered: seen,
        fault,
    }
}

/// Rebind the walk's discovered positions to the corresponding stored pins and owners.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_walk_projection_rule(pins@, discovered@, result),
))]
pub fn project_profile_walk<'a>(
    pins: &[ProfileWalkPin<'a>],
    discovered: &[bool],
) -> Option<RetainedProfilePins<'a>> {
    if pins.len() != discovered.len() {
        return None;
    }
    let mut revisions = Vec::new();
    let mut owners = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= pins.len(), pins.len() == discovered.len(),
            revisions@ == profile_revision_prefix(pins@, discovered@, index as nat),
            owners@ == profile_owner_prefix(pins@, discovered@, index as nat),
        decreases pins.len() - index,
    ))]
    while index < pins.len() {
        if discovered[index] {
            let pin = &pins[index];
            revisions.push(pin.key);
            if let ProfilePinParent::Owned { id, subject, .. } = pin.parent {
                owners.push((id, subject));
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(profile_revision_prefix, 2);
            reveal_with_fuel(profile_owner_prefix, 2);
        }
        index += 1;
    }
    Some(RetainedProfilePins { revisions, owners })
}

#[cfg(verus_keep_ghost)]
verus! {
pub struct ProfileWalkFrame {
    pub seen: Seq<bool>,
    pub pending: Seq<usize>,
    pub fault: Option<ProfileWalkFault>,
}

proof fn profile_seen_total_fits(flags: Seq<bool>)
    ensures profile_seen_total(flags) <= flags.len(),
    decreases flags.len(),
{
    if flags.len() > 0 {
        profile_seen_total_fits(flags.drop_last());
        reveal_with_fuel(profile_seen_total, 2);
    }
}

proof fn profile_new_pin_adds_one(flags: Seq<bool>, index: int)
    requires 0 <= index < flags.len(), !flags[index],
    ensures profile_seen_total(flags.update(index, true)) == profile_seen_total(flags) + 1,
    decreases flags.len(),
{
    let updated = flags.update(index, true);
    if index < flags.len() - 1 {
        profile_new_pin_adds_one(flags.drop_last(), index);
        assert(updated.drop_last() =~= flags.drop_last().update(index, true));
        assert(updated.last() == flags.last());
    } else {
        assert(updated.drop_last() =~= flags.drop_last());
        assert(updated.last() && !flags.last());
    }
    reveal_with_fuel(profile_seen_total, 2);
}

proof fn profile_walk_stays_stopped(nodes: Seq<ProfileWalkNode>, from: nat, to: nat)
    requires
        from <= to,
        profile_walk_stopped(profile_walk_after(nodes, from)),
    ensures profile_walk_after(nodes, to) == profile_walk_after(nodes, from),
    decreases to - from,
{
    if from < to {
        profile_walk_stays_stopped(nodes, from, (to - 1) as nat);
        reveal_with_fuel(profile_walk_after, 2);
    }
}
}
