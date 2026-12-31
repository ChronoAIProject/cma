use cma_runtime::desktop_admission::*;
use vstd::prelude::*;

verus! {

fn owner() -> (result: DesktopSession<'static>)
    ensures result.sandbox@ == "sandbox"@, result.runtime@ == "runtime"@,
        result.boot == Some("boot"), result.session@ == "session"@, result.epoch == 7
{
    DesktopSession { sandbox: "sandbox", runtime: "runtime", boot: Some("boot"), session: "session", epoch: 7 }
}

fn receiver() -> (result: DesktopReceiverIdentity<'static>)
    ensures result.sandbox@ == "sandbox"@, result.generation == 2,
        result.home == Some("home"), result.boot@ == "boot"@
{
    DesktopReceiverIdentity { sandbox: "sandbox", generation: 2, home: Some("home"), boot: "boot" }
}

pub fn check_same_desktop_session(a: DesktopSession<'_>, b: DesktopSession<'_>) {
    let retained = owner();
    let current = same_desktop_session(retained, retained);
    let older = same_desktop_session(retained, DesktopSession { epoch: 6, ..retained });
    assert(current && !older); // checks desktop_same_session_rule as desktop-same-session with desktop_admission_client::check_same_desktop_session in desktop_admission::desktop_same_session_contract
    let matched = same_desktop_session(a, b);
    assert(matched ==> a.sandbox@ == b.sandbox@ && a.runtime@ == b.runtime@ && a.session@ == b.session@ && a.epoch == b.epoch);
    assert((a.boot is None) != (b.boot is None) ==> !matched);
}

pub fn check_same_desktop_receiver(a: DesktopReceiverIdentity<'_>, b: DesktopReceiverIdentity<'_>) {
    let current = receiver();
    let matched = same_desktop_receiver(current, current);
    let moved = same_desktop_receiver(current, DesktopReceiverIdentity { generation: 3, ..current });
    assert(matched && !moved); // checks desktop_same_receiver_rule as desktop-same-receiver with desktop_admission_client::check_same_desktop_receiver in desktop_admission::desktop_same_receiver_contract
    let same = same_desktop_receiver(a, b);
    assert(same ==> a.sandbox@ == b.sandbox@ && a.generation == b.generation && a.boot@ == b.boot@);
    assert((a.home is None) != (b.home is None) ==> !same);
}

pub fn check_desktop_owner_scope(offered: DesktopSession<'_>, local: DesktopReceiverIdentity<'_>) {
    let offered_owner = owner();
    let local_receiver = receiver();
    let accepted = desktop_owner_scope(offered_owner, local_receiver);
    let foreign = desktop_owner_scope(DesktopSession { boot: Some("other"), ..offered_owner }, local_receiver);
    assert(accepted && !foreign); // checks desktop_owner_scope_rule as desktop-owner-scope with desktop_admission_client::check_desktop_owner_scope in desktop_admission::desktop_owner_scope_contract
    let unscoped = desktop_owner_scope(DesktopSession { boot: None, ..offered_owner }, local_receiver);
    assert(unscoped);
    let scoped = desktop_owner_scope(offered, local);
    assert(scoped ==> offered.sandbox@ == local.sandbox@);
    assert(scoped && offered.boot is Some ==> offered.boot->Some_0@ == local.boot@);
}

pub fn check_desktop_challenge_target(sandbox: &str, runtime: &str, offered: DesktopSession<'_>) {
    let offered_owner = owner();
    let current = desktop_challenge_target("sandbox", "runtime", offered_owner);
    let foreign = desktop_challenge_target("sandbox", "other-runtime", offered_owner);
    assert(current && !foreign); // checks desktop_challenge_target_rule as desktop-challenge-target with desktop_admission_client::check_desktop_challenge_target in desktop_admission::desktop_challenge_target_contract
    let matched = desktop_challenge_target(sandbox, runtime, offered);
    assert(matched ==> sandbox@ == offered.sandbox@ && runtime@ == offered.runtime@);
}

pub fn check_desktop_deadline(remaining: Option<u128>) {
    let deadline = desktop_deadline_current(Some(0));
    let next_tick = desktop_deadline_current(Some(1));
    let absent = desktop_deadline_current(None);
    assert(!deadline && next_tick && !absent); // checks desktop_deadline_rule as desktop-deadline with desktop_admission_client::check_desktop_deadline in desktop_admission::desktop_deadline_contract
    let active = desktop_deadline_current(remaining);
    assert(active ==> remaining is Some && remaining->Some_0 >= 1);
}

pub fn check_desktop_challenge_capacity(active: usize) {
    let full = desktop_challenge_available(16);
    let room = desktop_challenge_available(15);
    assert(!full && room); // checks desktop_challenge_capacity_rule as desktop-challenge-capacity with desktop_admission_client::check_desktop_challenge_capacity in desktop_admission::desktop_challenge_capacity_contract
    let available = desktop_challenge_available(active);
    assert(available ==> active + 1 <= 16);
}

pub fn check_desktop_new_epoch(retained: Option<u64>, offered: u64) {
    let replay = desktop_new_epoch(Some(7), 7);
    let successor = desktop_new_epoch(Some(7), 8);
    let first = desktop_new_epoch(None, 1);
    assert(!replay && successor && first); // checks desktop_new_epoch_rule as desktop-new-epoch with desktop_admission_client::check_desktop_new_epoch in desktop_admission::desktop_new_epoch_contract
    let accepted = desktop_new_epoch(retained, offered);
    assert(accepted && retained is Some ==> offered > retained->Some_0);
}

pub fn check_desktop_renewal_window(retained: Option<(i64, i64)>, offered: (i64, i64)) {
    let unchanged = desktop_renewal_window(Some((40, 60)), (40, 60));
    let shorter = desktop_renewal_window(Some((40, 60)), (41, 59));
    let absent = desktop_renewal_window(None, (41, 60));
    assert(unchanged && !shorter && !absent); // checks desktop_renewal_window_rule as desktop-renewal-window with desktop_admission_client::check_desktop_renewal_window in desktop_admission::desktop_renewal_window_contract
    let accepted = desktop_renewal_window(retained, offered);
    assert(retained matches Some((issued, expires)) ==> !accepted || (offered.0 >= issued && offered.1 >= expires));
}

pub fn check_desktop_revoke(supplied_receiver: DesktopReceiverIdentity<'_>, supplied_owner: DesktopSession<'_>) {
    let local = receiver();
    let retained_owner = owner();
    let current = desktop_can_revoke(Some((local, retained_owner)), local, retained_owner);
    let other_boot = desktop_can_revoke(Some((local, retained_owner)), DesktopReceiverIdentity { boot: "other", ..local }, retained_owner);
    let absent = desktop_can_revoke(None, local, retained_owner);
    assert(current && !other_boot && !absent); // checks desktop_revoke_rule as desktop-revoke with desktop_admission_client::check_desktop_revoke in desktop_admission::desktop_revoke_contract
    let accepted = desktop_can_revoke(Some((local, retained_owner)), supplied_receiver, supplied_owner);
    assert(accepted ==> supplied_receiver.boot@ == "boot"@ && supplied_owner.epoch == 7);
}

pub fn check_desktop_retired(recorded: DesktopSession<'_>, supplied: DesktopSession<'_>, retired: bool) {
    let retained_owner = owner();
    let terminal = desktop_revocation_retained(Some((retained_owner, true)), retained_owner);
    let active = desktop_revocation_retained(Some((retained_owner, false)), retained_owner);
    let absent = desktop_revocation_retained(None, retained_owner);
    assert(terminal && !active && !absent); // checks desktop_retired_rule as desktop-retired with desktop_admission_client::check_desktop_retired in desktop_admission::desktop_retired_contract
    let confirmed = desktop_revocation_retained(Some((recorded, retired)), supplied);
    assert(confirmed ==> retired && recorded.epoch == supplied.epoch && recorded.session@ == supplied.session@);
}

pub fn check_desktop_live_floor(recorded: DesktopSession<'_>, supplied: DesktopSession<'_>, retired: bool) {
    let local = receiver();
    let retained_owner = owner();
    let active = desktop_live_floor(Some((local, retained_owner, false)), local, retained_owner);
    let terminal = desktop_live_floor(Some((local, retained_owner, true)), local, retained_owner);
    let absent = desktop_live_floor(None, local, retained_owner);
    assert(active && !terminal && !absent); // checks desktop_live_floor_rule as desktop-live-floor with desktop_admission_client::check_desktop_live_floor in desktop_admission::desktop_live_floor_contract
    let current = desktop_live_floor(Some((local, recorded, retired)), local, supplied);
    assert(current ==> !retired && recorded.epoch == supplied.epoch && recorded.session@ == supplied.session@);
}

}
