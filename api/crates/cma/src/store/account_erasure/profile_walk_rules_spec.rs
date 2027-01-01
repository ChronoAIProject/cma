verus! {

pub open spec fn profile_owned_root_prefix(observed: Seq<(&str, bool)>, count: nat) -> Seq<&str>
    decreases count,
{
    if count == 0 { seq![] }
    else {
        let earlier = profile_owned_root_prefix(observed, (count - 1) as nat);
        let (pin, owned) = observed[count - 1];
        if owned { earlier.push(pin) } else { earlier }
    }
}

pub open spec fn profile_retained_roots_rule(observed: Seq<(&str, bool)>, roots: Seq<&str>) -> bool {
    roots == profile_owned_root_prefix(observed, observed.len())
}

pub open spec fn profile_seed_flags(nodes: Seq<ProfileWalkNode>, count: nat) -> Seq<bool>
    decreases count,
{
    if count == 0 { seq![] }
    else { profile_seed_flags(nodes, (count - 1) as nat).push(nodes[count - 1].seed) }
}

pub open spec fn profile_seed_pending(nodes: Seq<ProfileWalkNode>, count: nat) -> Seq<usize>
    decreases count,
{
    if count == 0 { seq![] }
    else {
        let prior = profile_seed_pending(nodes, (count - 1) as nat);
        if nodes[count - 1].seed { prior.push((count - 1) as usize) } else { prior }
    }
}

pub open spec fn profile_pop_pin(frame: ProfileWalkFrame) -> ProfileWalkFrame {
    ProfileWalkFrame { pending: frame.pending.drop_last(), ..frame }
}

pub open spec fn profile_walk_child(nodes: Seq<ProfileWalkNode>, child: usize, frame: ProfileWalkFrame) -> ProfileWalkFrame {
    if frame.fault.is_some() {
        frame
    } else if child >= nodes.len() {
        ProfileWalkFrame { fault: Some(ProfileWalkFault::InvalidGraph), ..frame }
    } else if nodes[child as int].owner is Owned && !frame.seen[child as int] {
        ProfileWalkFrame {
            seen: frame.seen.update(child as int, true),
            pending: frame.pending.push(child),
            ..frame
        }
    } else {
        frame
    }
}

pub open spec fn profile_walk_children(
    nodes: Seq<ProfileWalkNode>, children: Seq<usize>, count: nat, initial: ProfileWalkFrame,
) -> ProfileWalkFrame
    decreases count,
{
    if count == 0 { initial }
    else {
        profile_walk_child(nodes, children[count - 1],
            profile_walk_children(nodes, children, (count - 1) as nat, initial))
    }
}

pub open spec fn profile_walk_stopped(frame: ProfileWalkFrame) -> bool {
    frame.pending.len() == 0 || frame.fault.is_some()
}

pub open spec fn profile_walk_next(nodes: Seq<ProfileWalkNode>, frame: ProfileWalkFrame) -> ProfileWalkFrame {
    if profile_walk_stopped(frame) { frame }
    else {
        let pin = frame.pending.last();
        let popped = profile_pop_pin(frame);
        if pin >= nodes.len() {
            ProfileWalkFrame { fault: Some(ProfileWalkFault::InvalidGraph), ..popped }
        } else {
            match nodes[pin as int].owner {
                ProfileWalkOwner::InvalidKey => ProfileWalkFrame { fault: Some(ProfileWalkFault::InvalidPin), ..popped },
                ProfileWalkOwner::Missing => ProfileWalkFrame { fault: Some(ProfileWalkFault::MissingOwner), ..popped },
                ProfileWalkOwner::Owned => match nodes[pin as int].children {
                    Some(children) => profile_walk_children(nodes, children@, children@.len(), popped),
                    None => ProfileWalkFrame { fault: Some(ProfileWalkFault::MissingRevision(pin)), ..popped },
                },
            }
        }
    }
}

pub open spec fn profile_walk_after(nodes: Seq<ProfileWalkNode>, steps: nat) -> ProfileWalkFrame
    decreases steps,
{
    if steps == 0 {
        ProfileWalkFrame {
            seen: profile_seed_flags(nodes, nodes.len()),
            pending: profile_seed_pending(nodes, nodes.len()),
            fault: None,
        }
    } else {
        profile_walk_next(nodes, profile_walk_after(nodes, (steps - 1) as nat))
    }
}

pub open spec fn profile_seen_total(seen: Seq<bool>) -> nat
    decreases seen.len(),
{
    if seen.len() == 0 { 0 }
    else { profile_seen_total(seen.drop_last()) + if seen.last() { 1nat } else { 0nat } }
}

pub open spec fn profile_walk_rule(nodes: Seq<ProfileWalkNode>, result: ProfileWalk) -> bool {
    let final_frame = profile_walk_after(nodes, nodes.len());
    &&& profile_walk_stopped(final_frame)
    &&& result.discovered@ == final_frame.seen
    &&& result.fault == final_frame.fault
}

pub open spec fn profile_revision_prefix<'a>(
    pins: Seq<ProfileWalkPin<'a>>, discovered: Seq<bool>, count: nat,
) -> Seq<&'a str>
    decreases count,
{
    if count == 0 { seq![] }
    else {
        let prior = profile_revision_prefix(pins, discovered, (count - 1) as nat);
        if discovered[count - 1] { prior.push(pins[count - 1].key) } else { prior }
    }
}

pub open spec fn profile_owner_prefix<'a>(
    pins: Seq<ProfileWalkPin<'a>>, discovered: Seq<bool>, count: nat,
) -> Seq<(&'a str, &'a str)>
    decreases count,
{
    if count == 0 { seq![] }
    else {
        let prior = profile_owner_prefix(pins, discovered, (count - 1) as nat);
        match pins[count - 1].parent {
            ProfilePinParent::Owned { id, subject, .. } if discovered[count - 1] => prior.push((id, subject)),
            _ => prior,
        }
    }
}

pub open spec fn profile_walk_projection_rule(
    pins: Seq<ProfileWalkPin<'_>>, discovered: Seq<bool>, result: Option<RetainedProfilePins<'_>>,
) -> bool {
    if pins.len() != discovered.len() {
        result.is_none()
    } else {
        result matches Some(retained)
            && retained.revisions@ == profile_revision_prefix(pins, discovered, pins.len())
            && retained.owners@ == profile_owner_prefix(pins, discovered, pins.len())
    }
}

}
