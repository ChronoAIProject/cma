use cma_runtime::desktop_admission::{DesktopReceiverIdentity, DesktopSession};
use cma_runtime::desktop_custody::*;
use cma_runtime::enforcement::same_bytes;
use vstd::prelude::*;

verus! {

fn floor() -> (value: DesktopFloor<'static>)
    ensures value.format == 1, value.issued_ms == 100, value.expires_ms == 200, !value.retired,
        value.receiver.sandbox@ == "sandbox"@, value.receiver.generation == 2,
        value.receiver.home is None, value.receiver.boot == "boot",
        value.owner.sandbox@ == "sandbox"@, value.owner.runtime@ == "runtime"@,
        value.owner.boot == Some("boot"), value.owner.session@ == "session"@, value.owner.epoch == 7
{
    DesktopFloor {
        format: 1,
        receiver: DesktopReceiverIdentity { sandbox: "sandbox", generation: 2, home: None, boot: "boot" },
        owner: DesktopSession { sandbox: "sandbox", runtime: "runtime", boot: Some("boot"), session: "session", epoch: 7 },
        issued_ms: 100, expires_ms: 200, retired: false,
    }
}

pub fn check_initial_custody(observed: Result<Option<u64>, ()>) {
    let fresh = desktop_initial_custody::<u64>(Ok(None));
    let loaded = desktop_initial_custody(Ok(Some(7u64)));
    let corrupt = desktop_initial_custody::<u64>(Err(()));
    assert(fresh.record is None && !fresh.poisoned && !fresh.legacy_closed && loaded.record == Some(7u64) && loaded.legacy_closed && corrupt.record is None && corrupt.poisoned && corrupt.legacy_closed); // checks desktop_initial_custody_rule as custody-initial with desktop_custody_client::check_initial_custody in desktop_custody::desktop_initial_contract
    let initial = desktop_initial_custody(observed);
    assert(initial.record matches Some(record) ==> initial.legacy_closed && !initial.poisoned && observed == Ok(Some(record)));
}

pub fn check_floor_equality(first: DesktopFloor<'_>, second: DesktopFloor<'_>) {
    let existing = floor();
    let same = desktop_floor_equal(existing, existing);
    let renewed = desktop_floor_equal(existing, DesktopFloor { expires_ms: 201, ..existing });
    let retired = desktop_floor_equal(existing, DesktopFloor { retired: true, ..existing });
    assert(same && !renewed && !retired); // checks desktop_floor_equality_rule as custody-floor-equality with desktop_custody_client::check_floor_equality in desktop_custody::desktop_equality_contract
    let equal = desktop_floor_equal(first, second);
    assert(equal ==> first.owner.epoch == second.owner.epoch && first.retired == second.retired && first.expires_ms == second.expires_ms);
}

pub fn check_retained_custody(memory: Option<DesktopFloor<'_>>, disk: Result<Option<DesktopFloor<'_>>, ()>) {
    let incumbent = floor();
    let same = desktop_retained_custody(Some(incumbent), Ok(Some(incumbent)));
    let missing = desktop_retained_custody(Some(incumbent), Ok(None));
    let failed = desktop_retained_custody(None, Err(()));
    let empty = desktop_retained_custody(None, Ok(None));
    assert(same && !missing && !failed && empty); // checks desktop_retained_custody_rule as custody-retained with desktop_custody_client::check_retained_custody in desktop_custody::desktop_retained_contract
    let held = desktop_retained_custody(memory, disk);
    assert(held ==> disk is Ok);
}

pub fn check_custody_write(current: Option<DesktopFloor<'_>>, offered: DesktopFloor<'_>) {
    let existing = floor();
    let identical = desktop_floor_write_required(Some(existing), existing);
    let changed = desktop_floor_write_required(Some(existing), DesktopFloor { retired: true, ..existing });
    let first = desktop_floor_write_required(None, existing);
    assert(!identical && changed && first); // checks desktop_floor_write_rule as custody-floor-write with desktop_custody_client::check_custody_write in desktop_custody::desktop_write_contract
    let needed = desktop_floor_write_required(current, offered);
    assert(current is None ==> needed);
}

pub fn check_custody_namespace(directory: bool, linked: bool) {
    let directory_only = desktop_floor_namespace(true, false);
    let symbolic = desktop_floor_namespace(true, true);
    let regular = desktop_floor_namespace(false, false);
    assert(directory_only && !symbolic && !regular); // checks desktop_floor_namespace_rule as custody-namespace with desktop_custody_client::check_custody_namespace in desktop_custody::desktop_namespace_contract
    let accepted = desktop_floor_namespace(directory, linked);
    assert(accepted ==> directory && !linked);
}

pub fn check_custody_marker(bytes: &[u8]) {
    let pattern: &[u8] = b"cma-desktop-owner-v1\n";
    let missing: &[u8] = b"cma-desktop-owner-v1";
    proof {
        reveal_byteslit(b"cma-desktop-owner-v1\n");
    }
    assert forall|i: int| 0 <= i < pattern@.len()
        implies #[trigger] pattern@[i] == pattern@[i] by {}
    assert(pattern@ == b"cma-desktop-owner-v1\n"@);
    assert(same_bytes(pattern@, pattern@));
    assert(missing@.len() != pattern@.len());
    let marker = desktop_floor_marker_matches(pattern);
    let no_newline = desktop_floor_marker_matches(missing);
    assert(marker && !no_newline); // checks desktop_floor_marker_rule as custody-marker with desktop_custody_client::check_custody_marker in desktop_custody::desktop_marker_contract
    let accepted = desktop_floor_marker_matches(bytes);
    assert(accepted ==> bytes@.len() == 21);
}

pub fn check_custody_format(version: u32) {
    let v1 = desktop_floor_format(1);
    let v2 = desktop_floor_format(2);
    assert(v1 && !v2); // checks desktop_floor_format_rule as custody-format with desktop_custody_client::check_custody_format in desktop_custody::desktop_format_contract
    let valid = desktop_floor_format(version);
    assert(valid ==> version == 1);
}

pub fn check_custody_owner(receiver: DesktopReceiverIdentity<'_>, owner: DesktopSession<'_>) {
    let original = floor();
    proof {
        reveal_strlit("boot");
        reveal_strlit("previous");
        assert("boot"@.len() == 4);
        assert("boot"@[0] == 'b' && "previous"@[0] == 'p');
    }
    let exact = desktop_floor_owner(original.receiver, original.owner);
    let stale = desktop_floor_owner(DesktopReceiverIdentity { boot: "previous", ..original.receiver }, original.owner);
    let absent = desktop_floor_owner(DesktopReceiverIdentity { generation: 0, ..original.receiver }, original.owner);
    assert(exact && !stale && !absent); // checks desktop_floor_owner_rule as custody-owner with desktop_custody_client::check_custody_owner in desktop_custody::desktop_floor_owner_contract
    let accepted = desktop_floor_owner(receiver, owner);
    assert(accepted ==> owner.sandbox@ == receiver.sandbox@ && receiver.generation > 0);
}

pub fn check_custody_size(bytes: u64) {
    let complete = desktop_floor_size(8192);
    let oversized = desktop_floor_size(8193);
    assert(complete && !oversized); // checks desktop_floor_size_rule as custody-size with desktop_custody_client::check_custody_size in desktop_custody::desktop_size_contract
    let valid = desktop_floor_size(bytes);
    assert(valid ==> bytes < 8193);
}

pub fn check_custody_create(observed: FloorCreateObservation<u64>) {
    let opened = desktop_floor_create(FloorCreateObservation::Created(17u64));
    let occupied = desktop_floor_create::<u64>(FloorCreateObservation::Occupied);
    let failed = desktop_floor_create::<u64>(FloorCreateObservation::Unavailable);
    assert(opened == FloorCreateStep::Use(17u64) && occupied is Retry && failed is Refuse); // checks desktop_floor_create_rule as custody-create with desktop_custody_client::check_custody_create in desktop_custody::desktop_create_contract
    let step = desktop_floor_create(observed);
    assert(step matches FloorCreateStep::Use(file) ==> observed == FloorCreateObservation::Created(file));
}

pub fn check_custody_session(poisoned: bool, current: u64, held: u64, legacy_closed: bool, owner: Option<u64>) {
    let admitted = desktop_session_step(false, 7, 7, true, Some(17u64));
    let old = desktop_session_step(false, 8, 7, false, Some(17u64));
    let legacy = desktop_session_step::<u64>(false, 7, 7, false, None);
    let closed = desktop_session_step::<u64>(false, 7, 7, true, None);
    assert(admitted == DesktopSessionStep::CheckOwner(17u64) && old is Refuse && legacy is Legacy && closed is Refuse); // checks desktop_session_step_rule as custody-session with desktop_custody_client::check_custody_session in desktop_custody::desktop_session_contract
    let step = desktop_session_step(poisoned, current, held, legacy_closed, owner);
    assert(step is CheckOwner ==> !poisoned && current == held && owner is Some);
    assert(step is Legacy ==> !poisoned && current == held && !legacy_closed);
}

pub fn check_custody_finish(current: u64, completed: u64) {
    let active = desktop_finish_revision(7, 7);
    let stale = desktop_finish_revision(8, 7);
    assert(active && !stale); // checks desktop_finish_revision_rule as custody-finish with desktop_custody_client::check_custody_finish in desktop_custody::desktop_finish_contract
    let confirmed = desktop_finish_revision(current, completed);
    assert(confirmed ==> current == completed);
}

pub fn check_custody_revision(current: u64) {
    let next = desktop_next_revision(7);
    let last = desktop_next_revision(u64::MAX - 1);
    let exhausted = desktop_next_revision(u64::MAX);
    assert(next == Some(8) && last == Some(u64::MAX) && exhausted is None); // checks desktop_next_revision_rule as custody-revision with desktop_custody_client::check_custody_revision in desktop_custody::desktop_revision_contract
    let next = desktop_next_revision(current);
    assert(next matches Some(new) ==> new > current);
}

pub fn check_custody_retire(record: Option<u64>) {
    let retired = desktop_retire_floor(Some(7u64));
    let missing = desktop_retire_floor::<u64>(None);
    assert(retired == Some((7u64, true)) && missing is None); // checks desktop_retire_floor_rule as custody-retire with desktop_custody_client::check_custody_retire in desktop_custody::desktop_retire_contract
    let selected = desktop_retire_floor(record);
    assert(selected matches Some((original, retired)) ==> retired && record == Some(original));
}

pub fn check_custody_observe(poisoned: bool) {
    let clean = desktop_observe_custody(false);
    let compromised = desktop_observe_custody(true);
    assert(clean && !compromised); // checks desktop_observe_custody_rule as custody-observe with desktop_custody_client::check_custody_observe in desktop_custody::desktop_observe_contract
    let observe = desktop_observe_custody(poisoned);
    assert(observe ==> !poisoned);
}

}
