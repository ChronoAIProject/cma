use crate::desktop_admission::{desktop_session_key, desktop_receiver_key, desktop_owner_scope_rule};
use crate::enforcement::exact_bytes_rule;

verus! {

pub open spec fn desktop_initial_custody_rule<T>(
    loaded: Result<Option<T>, ()>, initial: InitialDesktopFloor<T>,
) -> bool {
    &&& initial.poisoned <==> (loaded is Err)
    &&& initial.legacy_closed <==> !(loaded matches Ok(record) && record is None)
    &&& initial.record matches Some(record) ==> loaded == Ok(Some(record))
    &&& loaded matches Ok(Some(record)) ==> initial.record == Some(record)
}

pub open spec fn desktop_floor_key(floor: DesktopFloor<'_>) ->
    (u32, (Seq<char>, u64, Option<Seq<char>>, Seq<char>),
    (Seq<char>, Seq<char>, Option<Seq<char>>, Seq<char>, u64), i64, i64, bool)
{
    (floor.format, desktop_receiver_key(floor.receiver), desktop_session_key(floor.owner),
     floor.issued_ms, floor.expires_ms, floor.retired)
}

pub open spec fn desktop_floor_equality_rule(left: DesktopFloor<'_>, right: DesktopFloor<'_>, equal: bool) -> bool {
    equal <==> desktop_floor_key(left) == desktop_floor_key(right)
}

pub open spec fn desktop_retained_custody_rule(
    memory: Option<DesktopFloor<'_>>, disk: Result<Option<DesktopFloor<'_>>, ()>, held: bool,
) -> bool {
    held <==> (memory is None && disk == Ok(None))
        || (memory matches Some(expected) && disk matches Ok(Some(observed))
            && desktop_floor_key(expected) == desktop_floor_key(observed))
}

pub open spec fn desktop_floor_write_rule(current: Option<DesktopFloor<'_>>, requested: DesktopFloor<'_>, needed: bool) -> bool {
    !needed <==> (current matches Some(existing) && desktop_floor_key(existing) == desktop_floor_key(requested))
}

pub open spec fn desktop_floor_namespace_rule(directory: bool, linked: bool, valid: bool) -> bool {
    valid <==> ((directory, linked) == (true, false))
}

pub open spec fn desktop_floor_marker_rule(read: &[u8], valid: bool) -> bool {
    valid <==> exact_bytes_rule(read@, b"cma-desktop-owner-v1\n"@, true)
}

pub open spec fn desktop_floor_format_rule(version: u32, valid: bool) -> bool {
    valid <==> version == 1
}

pub open spec fn desktop_floor_owner_rule(receiver: DesktopReceiverIdentity<'_>, owner: DesktopSession<'_>, valid: bool) -> bool {
    valid <==> (desktop_owner_scope_rule(owner, receiver, true) && receiver.generation > 0 && receiver.boot@.len() > 0)
}

pub open spec fn desktop_floor_size_rule(bytes: u64, valid: bool) -> bool {
    !valid <==> bytes >= 8193
}

pub open spec fn desktop_floor_create_rule<T>(observed: FloorCreateObservation<T>, step: FloorCreateStep<T>) -> bool {
    &&& (step is Retry) <==> observed is Occupied
    &&& (step is Refuse) <==> observed is Unavailable
    &&& step matches FloorCreateStep::Use(file) ==> observed == FloorCreateObservation::Created(file)
}

pub open spec fn desktop_session_step_rule<T>(
    poisoned: bool, current: u64, registered: u64, legacy_closed: bool, owner: Option<T>,
    step: DesktopSessionStep<T>,
) -> bool {
    let eligible = !poisoned && current == registered;
    &&& (step is Legacy) <==> eligible && owner is None && !legacy_closed
    &&& (step is CheckOwner) <==> eligible && owner is Some
    &&& step matches DesktopSessionStep::CheckOwner(checked) ==> owner == Some(checked)
}

pub open spec fn desktop_finish_revision_rule(current_revision: u64, completed_revision: u64, current: bool) -> bool {
    current <==> current_revision == completed_revision
}

pub open spec fn desktop_next_revision_rule(current: u64, next: Option<u64>) -> bool {
    &&& (next is None) <==> current == u64::MAX
    &&& next matches Some(value) ==> value == current + 1
}

pub open spec fn desktop_retire_floor_rule<T>(record: Option<T>, plan: Option<(T, bool)>) -> bool {
    &&& (plan is Some) <==> record is Some
    &&& plan matches Some((original, retired)) ==> record == Some(original) && retired
}

pub open spec fn desktop_observe_custody_rule(poisoned: bool, observe: bool) -> bool {
    observe <==> !poisoned
}

}
