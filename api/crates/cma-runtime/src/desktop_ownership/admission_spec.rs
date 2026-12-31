verus! {

pub open spec fn desktop_optional_text(text: Option<&str>) -> Option<Seq<char>> {
    match text {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn desktop_session_key(session: DesktopSession<'_>) ->
    (Seq<char>, Seq<char>, Option<Seq<char>>, Seq<char>, u64)
{
    (session.sandbox@, session.runtime@, desktop_optional_text(session.boot), session.session@, session.epoch)
}

pub open spec fn desktop_receiver_key(receiver: DesktopReceiverIdentity<'_>) ->
    (Seq<char>, u64, Option<Seq<char>>, Seq<char>)
{
    (receiver.sandbox@, receiver.generation, desktop_optional_text(receiver.home), receiver.boot@)
}

pub open spec fn desktop_same_session_rule(left: DesktopSession<'_>, right: DesktopSession<'_>, matched: bool) -> bool {
    matched <==> desktop_session_key(left) == desktop_session_key(right)
}

pub open spec fn desktop_same_receiver_rule(
    left: DesktopReceiverIdentity<'_>, right: DesktopReceiverIdentity<'_>, matched: bool,
) -> bool {
    matched <==> desktop_receiver_key(left) == desktop_receiver_key(right)
}

pub open spec fn desktop_owner_scope_rule(
    owner: DesktopSession<'_>, receiver: DesktopReceiverIdentity<'_>, accepted: bool,
) -> bool {
    let scope = desktop_optional_text(owner.boot);
    accepted <==> (owner.sandbox@ == receiver.sandbox@ && (scope is None || scope == Some(receiver.boot@)))
}

pub open spec fn desktop_challenge_target_rule(
    sandbox: &str, runtime: &str, owner: DesktopSession<'_>, matched: bool,
) -> bool {
    matched <==> (sandbox@, runtime@) == (owner.sandbox@, owner.runtime@)
}

pub open spec fn desktop_deadline_rule(remaining_ns: Option<u128>, current: bool) -> bool {
    current <==> (remaining_ns matches Some(nanos) && nanos > 0)
}

pub open spec fn desktop_challenge_capacity_rule(active: usize, accepted: bool) -> bool {
    accepted <==> active + 1 <= 16
}

pub open spec fn desktop_new_epoch_rule(retained: Option<u64>, offered: u64, accepted: bool) -> bool {
    accepted <==> !(retained matches Some(epoch) && epoch >= offered)
}

pub open spec fn desktop_renewal_window_rule(
    retained: Option<(i64, i64)>, offered: (i64, i64), accepted: bool,
) -> bool {
    accepted <==> (retained matches Some(window) && !(offered.0 < window.0 || offered.1 < window.1))
}

pub open spec fn desktop_revoke_rule(
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>)>,
    receiver: DesktopReceiverIdentity<'_>, owner: DesktopSession<'_>, accepted: bool,
) -> bool {
    accepted <==> (
        retained matches Some((bound_receiver, bound_owner))
        && (desktop_receiver_key(bound_receiver), desktop_session_key(bound_owner))
            == (desktop_receiver_key(receiver), desktop_session_key(owner))
    )
}

pub open spec fn desktop_retired_rule(
    retained: Option<(DesktopSession<'_>, bool)>, owner: DesktopSession<'_>, confirmed: bool,
) -> bool {
    confirmed <==> (
        retained matches Some((bound, retired)) && retired
        && desktop_session_key(bound) == desktop_session_key(owner)
    )
}

pub open spec fn desktop_live_floor_rule(
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>, bool)>,
    receiver: DesktopReceiverIdentity<'_>, owner: DesktopSession<'_>, current: bool,
) -> bool {
    current <==> (
        retained matches Some((bound_receiver, bound_owner, retired)) && !retired
        && (desktop_receiver_key(bound_receiver), desktop_session_key(bound_owner))
            == (desktop_receiver_key(receiver), desktop_session_key(owner))
    )
}

}
