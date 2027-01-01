use cma_core_store::sandbox_storage::sandbox_records::rules::*;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_nullable_text(value: &str, other: &str)
    requires value@ != other@,
{
    let same = nullable_text_matches(TextColumn::Text(value), Some(value));
    let empty = nullable_text_matches(TextColumn::Null, None);
    let different = nullable_text_matches(TextColumn::Text(other), Some(value));
    let lost = nullable_text_matches(TextColumn::Null, Some(value));
    let left = nullable_text_matches(TextColumn::Text(value), None);
    let missing = nullable_text_matches(TextColumn::Missing, None);
    let typed = nullable_text_matches(TextColumn::Other, None);
    assert(same && empty && !different && !lost && !left && !missing && !typed); // checks nullable_text_rule with sandbox_records_client::check_nullable_text in sandbox_records::an_optional_column_is_text_or_a_stored_null
}

pub fn check_sandbox_identity(id: &str, owner: &str, name: &str, status: &str, kind: &str, launch: &str, version: &str, other: &str)
    requires other@ != id@, other@ != launch@, other@ != status@,
{
    let value = SandboxIdentity { id, owner, name, status, origin_type: kind, origin_launch: Some(launch), origin_operation: None, runtime_version: Some(version) };
    let row = SandboxIdentity {
        id: Some(id), owner: Some(owner), name: Some(name), status: Some(status), origin_type: Some(kind),
        origin_launch: TextColumn::Text(launch), origin_operation: TextColumn::Null, runtime_version: TextColumn::Text(version),
    };
    let same = sandbox_identity_matches(row, value);
    let older = sandbox_identity_matches(SandboxIdentity { origin_operation: TextColumn::Missing, ..row }, value);
    let moved = sandbox_identity_matches(SandboxIdentity { status: Some(other), ..row }, value);
    let stranger = sandbox_identity_matches(SandboxIdentity { id: Some(other), ..row }, value);
    let launched = sandbox_identity_matches(SandboxIdentity { origin_launch: TextColumn::Text(other), ..row }, value);
    let unset = sandbox_identity_matches(SandboxIdentity { origin_launch: TextColumn::Missing, ..row }, value);
    let claimed = sandbox_identity_matches(SandboxIdentity { origin_operation: TextColumn::Text(other), ..row }, value);
    assert(same && older && !moved && !stranger && !launched && !unset && !claimed); // checks sandbox_identity_rule with sandbox_records_client::check_sandbox_identity in sandbox_records::only_a_missing_origin_operation_counts_as_null
}

pub fn check_sandbox_progress(updated: &str, ready: &str, retired: &str, other: &str)
    requires other@ != updated@,
{
    let value = SandboxProgress { updated_at: updated, work_ready_at: ready, revision: 7i64, retired_at: Some(retired), purge_after: None, lease_expires_at: None };
    let row = SandboxProgress {
        updated_at: Some(updated), work_ready_at: Some(ready), revision: Some(7i64),
        retired_at: TextColumn::Text(retired), purge_after: TextColumn::Null, lease_expires_at: TextColumn::Null,
    };
    let same = sandbox_progress_matches(row, value);
    let later = sandbox_progress_matches(SandboxProgress { updated_at: Some(other), ..row }, value);
    let revision = sandbox_progress_matches(SandboxProgress { revision: Some(8i64), ..row }, value);
    let live = sandbox_progress_matches(SandboxProgress { retired_at: TextColumn::Null, ..row }, value);
    let leased = sandbox_progress_matches(SandboxProgress { lease_expires_at: TextColumn::Text(other), ..row }, value);
    let missing = sandbox_progress_matches(SandboxProgress { purge_after: TextColumn::Missing, ..row }, value);
    assert(same && !later && !revision && !live && !leased && !missing); // checks sandbox_progress_rule with sandbox_records_client::check_sandbox_progress in sandbox_records::every_progress_column_must_equal_the_sandbox
}

pub fn check_work_hint() {
    let claimed = work_hint_matches(Some(true), true);
    let old = work_hint_matches(Some(true), false);
    let idle = work_hint_matches(Some(false), false);
    let lost = work_hint_matches(Some(false), true);
    let missing = work_hint_matches(None, false);
    assert(claimed && old && idle && !lost && !missing); // checks work_hint_rule with sandbox_records_client::check_work_hint in sandbox_records::a_claimed_sandbox_needs_its_work_hint
}

pub fn check_sandbox_work_columns(at: &str) {
    let vacant = sandbox_work_columns::<&str>(None);
    let claimed = sandbox_work_columns(Some(at));
    assert(!vacant.0 && vacant.1 is None && claimed.0 && claimed.1 == Some(at)); // checks sandbox_work_columns_rule with sandbox_records_client::check_sandbox_work_columns in sandbox_records::sandbox_row_indexes_the_exact_ordinary_work_lease
}

pub fn check_origin_key(key: &str) {
    let admitted = origin_key_admitted(key);
    let ghost visible = exists |i: int| 0 <= i < key@.len() && !(#[trigger] key@[i]).is_whitespace();
    let ghost controls = exists |i: int| 0 <= i < key@.len() && control_character(#[trigger] key@[i]);
    assert(admitted == (visible && encode_utf8(key@).len() <= 128 && !controls)); // checks origin_key_rule with sandbox_records_client::check_origin_key in sandbox_records::an_origin_key_is_visible_and_bounded
}

pub fn check_row_route() {
    let held = row_route(true, false);
    let both = row_route(true, true);
    let sealed = row_route(false, true);
    let ordinary = row_route(false, false);
    assert(held is Refuse && both is Refuse && sealed is Original && ordinary is Consume); // checks row_route_rule with sandbox_records_client::check_row_route in sandbox_records::a_quarantined_or_sealed_row_is_never_consumed
}

pub fn check_new_row(key: &str) {
    let digest: &[u8] = &[b'a'; 64];
    let forged: &[u8] = &[b'A'; 64];
    let plain = new_row(None, None);
    let manual = new_row(None, Some(digest));
    let admitted = new_row(Some(key), Some(digest));
    let bare = new_row(Some(key), None);
    let bad = new_row(Some(key), Some(forged));
    let refused = new_row(None, Some(forged));
    proof { assert(!cma_core_store::rules::lower_hex_digit(forged@[0])); }
    let needs = Err::<NewRow, _>(NewRowRefusal::NeedsAdmission);
    let fingerprint = Err::<NewRow, _>(NewRowRefusal::Fingerprint);
    assert(plain == Ok::<_, NewRowRefusal>(NewRow::Plain) && manual == plain && admitted == Ok::<_, NewRowRefusal>(NewRow::Admitted) && bare == needs && bad == fingerprint && refused == fingerprint); // checks new_row_rule with sandbox_records_client::check_new_row in sandbox_records::an_origin_needs_a_valid_admission
}

pub fn check_replacement_row(evidence: &u8) {
    let ordinary = replacement_row_allowed::<u8>(None);
    let verified = replacement_row_allowed(Some(Some(evidence)));
    let pending = replacement_row_allowed::<u8>(Some(None));
    assert(ordinary && verified && !pending); // checks replacement_row_rule with sandbox_records_client::check_replacement_row in sandbox_records::a_pending_retirement_archive_blocks_replacement
}

fn check_sandbox_row() {
    let exact = sandbox_row_agrees(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, true, true);
    let identity = sandbox_row_agrees(false, || -> (r: Result<bool, u8>) requires false { Ok(true) }, true, true);
    let generation = sandbox_row_agrees(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) }, true, true);
    let unread = sandbox_row_agrees(true, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(7) { Err(7) }, true, true);
    let progress = sandbox_row_agrees(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, false, true);
    let hint = sandbox_row_agrees(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, true, false);
    assert(exact == Ok::<bool, u8>(true) && identity == Ok::<bool, u8>(false) && generation == Ok::<bool, u8>(false) && unread == Err::<bool, u8>(7) && progress == Ok::<bool, u8>(false) && hint == Ok::<bool, u8>(false)); // checks sandbox_row_rule with sandbox_records_client::check_sandbox_row in joined_evidence::a_foreign_sandbox_row_is_refused_before_its_generation
}

fn check_admitted_profile() {
    let exact = admitted_profile_agrees(true, true, true);
    let other = admitted_profile_agrees(false, true, true);
    let invalid = admitted_profile_agrees(true, false, true);
    let changed = admitted_profile_agrees(true, true, false);
    assert(exact && !other && !invalid && !changed); // checks admitted_profile_rule with sandbox_records_client::check_admitted_profile in joined_evidence::an_admitted_profile_needs_its_revision_content_and_digest
}

/// The same row has one answer, an error included.
proof fn a_sandbox_row_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    identity: bool, generation: F, progress: bool, hint: bool, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        sandbox_generation_answers(identity, generation),
        sandbox_row_rule(identity, generation, progress, hint, one),
        sandbox_row_rule(identity, generation, progress, hint, other),
    ensures
        one == other,
{
}

pub fn a_refused_row_names_its_own_reason() {
    let missing = new_row_refusal_text(NewRowRefusal::NeedsAdmission);
    let damaged = new_row_refusal_text(NewRowRefusal::Fingerprint);
    proof { reveal_strlit("origin-bound sandboxes require atomic admission"); reveal_strlit("sandbox admission fingerprint is invalid"); }
    assert(missing@.len() == 47 && damaged@.len() == 40 && missing@[0] == 'o' && damaged@[0] == 's'); // checks new_row_refusal_rule with sandbox_records_client::a_refused_row_names_its_own_reason in sandbox_records::an_origin_needs_a_valid_admission
}

}
