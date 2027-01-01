verus! {

pub open spec fn observed_session_list_supersession(
    total: usize, sample: Option<(usize, bool)>, result: SessionScan,
) -> bool {
    if sample is Some && sample->Some_0.1 {
        result is Superseded
    } else {
        let visited = if sample is Some { sample->Some_0.0 as int + 1 } else { 0 };
        if visited < total {
            match result {
                SessionScan::Read(position) => position as int == visited,
                _ => false,
            }
        } else {
            result is Clear
        }
    }
}

pub open spec fn owner_coordinates_match(left: ObservedOwner<'_>, right: ObservedOwner<'_>) -> bool {
    let same_target = match (left.identity, right.identity) {
        (OwnerIdentity::Agent { agent: a }, OwnerIdentity::Agent { agent: b }) => a@ == b@,
        (OwnerIdentity::Sandbox { sandbox: a, generation: b, home: c, boot: d },
         OwnerIdentity::Sandbox { sandbox: w, generation: x, home: y, boot: z }) =>
            a@ == w@ && b == x && c@ == y@ && d@ == z@,
        _ => false,
    };
    left.protocol == right.protocol && left.member@ == right.member@ && left.epoch == right.epoch && same_target
}

pub open spec fn exact_owner_rule(left: ObservedOwner<'_>, right: ObservedOwner<'_>, same: bool) -> bool {
    &&& (same ==> left.member@ == right.member@)
    &&& (same && left.member@ == right.member@ ==> owner_coordinates_match(left, right))
    &&& (owner_coordinates_match(left, right) ==> same)
}

pub open spec fn observed_owner_admission_rule(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>, retired: bool, allowed: bool,
) -> bool {
    let admissible = match current {
        None => true,
        Some(owner) => incoming.epoch > owner.epoch || (owner_coordinates_match(owner, incoming) && !retired),
    };
    &&& (allowed && current is Some && incoming.epoch == current->Some_0.epoch
        ==> owner_coordinates_match(current->Some_0, incoming) && !retired)
    &&& (allowed && (current is None || incoming.epoch != current->Some_0.epoch) ==> admissible)
    &&& (admissible ==> allowed)
}

pub open spec fn observed_owner_revocation_rule(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>, result: Revocation,
) -> bool {
    let obsolete = current is Some && incoming.epoch < current->Some_0.epoch;
    let conflict = current is Some && incoming.epoch == current->Some_0.epoch
        && !owner_coordinates_match(current->Some_0, incoming);
    &&& ((result is IgnoreObsolete) <==> obsolete)
    &&& (conflict ==> result is RefuseConflictingOwner)
    &&& (result is RefuseConflictingOwner ==> conflict)
    &&& ((!obsolete && !conflict) ==> result is Record)
}

pub open spec fn observed_owner_supersession_rule(
    announcement: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>, revoked: bool, result: bool,
) -> bool {
    let superseded = match (announcement, session) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(a), Some(s)) => a.epoch > s.epoch
            || (a.epoch == s.epoch && (revoked || !owner_coordinates_match(a, s))),
    };
    &&& (result ==> announcement is Some)
    &&& (result && announcement is Some ==> superseded)
    &&& (superseded ==> result)
}

pub open spec fn observed_owner_announcement_rule(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>, previous_revoked: bool, revoked: bool,
    result: bool,
) -> bool {
    let advances = match current {
        None => true,
        Some(owner) => incoming.epoch > owner.epoch
            || (owner_coordinates_match(owner, incoming) && revoked && !previous_revoked),
    };
    &&& (result && current is Some && incoming.epoch == current->Some_0.epoch
        ==> owner_coordinates_match(current->Some_0, incoming) && revoked && !previous_revoked)
    &&& (result && (current is None || incoming.epoch != current->Some_0.epoch) ==> advances)
    &&& (advances ==> result)
}

pub open spec fn owner_session_clock_rule(
    current: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>,
    required: bool, retired: bool, sample: bool,
) -> bool {
    let authorized = current is Some && session is Some
        && owner_coordinates_match(current->Some_0, session->Some_0);
    &&& (sample ==> !retired)
    &&& (sample ==> authorized && required)
    &&& (authorized && required && !retired ==> sample)
}

pub open spec fn observed_owner_session_rule(
    current: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>, required: bool, retired: bool,
    revision: u64, session_revision: u64, remaining_ns: Option<u128>, allowed: bool,
) -> bool {
    if session is None {
        allowed <==> (!required && revision == session_revision)
    } else {
        let authority = owner_session_clock_rule(current, session, required, retired, true);
        let live = remaining_ns is Some && remaining_ns->Some_0 > 0;
        &&& (allowed ==> authority)
        &&& (allowed ==> live)
        &&& (authority && live ==> allowed)
    }
}

}
