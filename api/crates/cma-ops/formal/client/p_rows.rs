use cma_ops::*;
use std::collections::HashSet;
use vstd::prelude::*;
use vstd::std_specs::hash::hash_set_inv;

verus! {

pub fn check_index_list(collection: &str) {
    let request = index_list(collection);
    assert(request.collection@ == collection@);
    assert(request.batch_size == 64 && request.max_time_ms == 2000); // checks index_list_rule as index-list-request with p_rows::check_index_list in mongo_boundary::index_read_kills_open_cursor_before_refusing_inventory
}

pub fn check_index_read(collection: &str, value: u64, cursor: i64) {
    let accepted = index_read(collection, Ok(value));
    let incomplete = index_read(collection, Err::<u64, _>(IndexResponseError::Incomplete));
    let open = index_read(collection, Err::<u64, _>(IndexResponseError::OpenCursor(cursor)));
    assert(accepted == IndexRead::Return(value) && incomplete is Refuse);
    let exact = match open {
        IndexRead::KillAndRefuse { collection: target, cursor: observed, max_time_ms } => {
            let matches_collection = target == collection;
            matches_collection && observed == cursor && max_time_ms == 2000
        }
        _ => false,
    };
    assert(exact); // checks index_read_rule as index-read-outcome with p_rows::check_index_read in mongo_boundary::index_read_kills_open_cursor_before_refusing_inventory
}

pub fn check_index_boolean(value: bool) {
    let missing = decode_index_boolean(IndexBoolean::Missing);
    let actual = decode_index_boolean(IndexBoolean::Present(value));
    let invalid = decode_index_boolean(IndexBoolean::Malformed);
    assert(missing == Some(false) && actual == Some(value) && invalid is None); // checks index_boolean_rule as index-boolean with p_rows::check_index_boolean in index_boundary::index_requires_one_ordered_full_match_and_a_bounded_name
}

pub fn check_expiry_plan() {
    let plan = expiry_plan();
    let exact = match (&plan.steps[0], &plan.steps[1], &plan.steps[2], &plan.steps[3]) {
        (ExpiryStep::Delete(delete), ExpiryStep::Observe(observe), ExpiryStep::RequireIndependentAbsence, ExpiryStep::Save(save)) =>
            delete.required_seconds == 25 && delete.timeout_seconds == 20
            && observe.required_seconds == 25 && observe.timeout_seconds == 20
            && save.required_seconds == 5 && save.timeout_seconds == 5,
        _ => false,
    };
    assert(exact && plan.claim.required_seconds == 5 && plan.claim.timeout_seconds == 5); // checks expiry_plan_rule as expiry-plan with p_rows::check_expiry_plan in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_expiry_deadline(now: i128) {
    let deadline = expiry_deadline(now);
    if let Some(instant) = deadline {
        assert(instant > now);
    }
    let crosses_epoch = expiry_deadline(-500_000_000);
    let last = expiry_deadline(i128::MAX - 60_000_000_000);
    let too_late = expiry_deadline(i128::MAX - 59_999_999_999);
    assert(crosses_epoch == Some(59_500_000_000i128) && last == Some(i128::MAX) && too_late is None); // checks expiry_deadline_rule as expiry-deadline with p_rows::check_expiry_deadline in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_epoch_parts(instant: i128) {
    let parts = epoch_parts(instant);
    if let Some(parts) = parts {
        assert(parts.before_epoch == (instant < 0));
        assert(parts.nanoseconds < 1_000_000_000);
    }
    let negative = epoch_parts(-1_000_000_001);
    let zero = epoch_parts(0);
    let too_large = epoch_parts(i128::MIN);
    assert(negative is Some && zero is Some && too_large is None);
    assert(negative->Some_0.before_epoch && negative->Some_0.seconds == 1 && negative->Some_0.nanoseconds == 1 && !zero->Some_0.before_epoch); // checks epoch_parts_rule as epoch-parts with p_rows::check_epoch_parts in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_scan_request(cursor: Option<&str>) {
    let request = scan_request(cursor);
    let first = scan_request(None);
    let later = scan_request(Some("opaque/next"));
    assert(request.cursor == cursor);
    assert(first.cursor is None && later.cursor == Some("opaque/next") && first.limit == 20 && later.limit == 20); // checks scan_request_rule as scan-request with p_rows::check_scan_request in scanner_refuses_the_page_after_4096_without_reading_it
}

pub fn check_scan_empty_history() {
    let history = scan_empty_history();
    assert(hash_set_inv(&history) && history.deep_view() == Set::<Seq<char>>::empty()); // checks scan_empty_history_rule as scan-empty-history with p_rows::check_scan_empty_history in orphan_scan_restarts_with_the_same_ports_and_empty_state
}

pub fn check_scan_start_progress() {
    let initial = scan_start_progress();
    let ghost exact = initial.cursor.is_none() && initial.pages == 0
        && initial.tokens.deep_view().is_empty() && initial.identities.deep_view().is_empty()
        && hash_set_inv(&initial.tokens) && hash_set_inv(&initial.identities);
    assert(exact); // checks scan_progress_initial_rule as scan-progress-initial with p_rows::check_scan_start_progress in orphan_scan_restarts_with_the_same_ports_and_empty_state
}

pub fn check_apply_scan_checkpoint() {
    let mut progress = scan_start_progress();
    let old_token = "first-token".to_string();
    let new_token = "next-token".to_string();
    let old_id = "first-id".to_string();
    let new_id = "next-id".to_string();
    let other_id = "other-id".to_string();
    let final_id = "final-id".to_string();
    let mut page = scan_empty_page();
    let seeded = record_orphan_identity(&progress.identities, &mut page, &old_id);
    assert(seeded);
    let first = apply_scan_checkpoint(&mut progress,
        ScanCheckpoint::Advance { count: 1, cursor: old_token, pages: 1 }, page);
    let mut page = scan_empty_page();
    let seeded = record_orphan_identity(&progress.identities, &mut page, &new_id);
    assert(seeded);
    let seeded = record_orphan_identity(&progress.identities, &mut page, &other_id);
    assert(seeded);
    let second = apply_scan_checkpoint(&mut progress,
        ScanCheckpoint::Advance { count: 2, cursor: new_token, pages: 2 }, page);
    let ghost exact = first == 1 && second == 2 && progress.pages == 2
        && progress.cursor.is_some() && progress.cursor->Some_0@ == "next-token"@
        && progress.tokens.deep_view() =~= set!["first-token"@, "next-token"@]
        && progress.identities.deep_view() =~= set!["first-id"@, "next-id"@, "other-id"@];
    assert(exact); // checks scan_progress_checkpoint_rule as scan-progress-checkpoint with p_rows::check_apply_scan_checkpoint in orphan_page_checks_precede_every_catalog_write
    let mut page = scan_empty_page();
    let seeded = record_orphan_identity(&progress.identities, &mut page, &final_id);
    assert(seeded);
    let finished = apply_scan_checkpoint(&mut progress, ScanCheckpoint::Reset { count: 1 }, page);
    assert(finished == 1 && progress.cursor.is_none() && progress.pages == 0
        && progress.tokens.deep_view().is_empty() && progress.identities.deep_view().is_empty());
}

pub fn check_scan_history(history: &HashSet<String>, value: &String)
    requires hash_set_inv(history),
{
    let found = scan_history_contains(history, value);
    assert(found == history.deep_view().contains(value@)); // checks scan_history_contains_rule as scan-history with p_rows::check_scan_history in orphan_page_checks_precede_every_catalog_write
}

pub fn check_scan_record_history() {
    let mut history = scan_empty_history();
    let first = "known".to_owned();
    let second = "next".to_owned();
    let other = "unseen".to_owned();
    scan_record_history(&mut history, first.clone());
    scan_record_history(&mut history, second.clone());
    scan_record_history(&mut history, first.clone());
    let kept = scan_history_contains(&history, &first);
    let recorded = scan_history_contains(&history, &second);
    let untouched = scan_history_contains(&history, &other);
    proof {
        reveal_strlit("known");
        reveal_strlit("next");
        reveal_strlit("unseen");
    }
    assert(kept && recorded && !untouched && hash_set_inv(&history)); // checks scan_record_history_rule as scan-record-history with p_rows::check_scan_record_history in orphan_tokens_bind_to_history_before_catalog_writes
}

pub fn check_scan_empty_page() {
    let page = scan_empty_page();
    assert(page.deep_view().dom() == Set::<Seq<char>>::empty() && vstd::std_specs::hash::hash_map_inv(&page)); // checks scan_empty_page_rule as scan-empty-page with p_rows::check_scan_empty_page in orphan_page_checks_precede_every_catalog_write
}

pub fn check_scan_merge_history() {
    let empty = scan_empty_history();
    let mut history = scan_empty_history();
    let mut page = scan_empty_page();
    let prior = "prior".to_owned();
    let fresh = "accepted".to_owned();
    let other = "unseen".to_owned();
    scan_record_history(&mut history, prior.clone());
    record_orphan_identity(&empty, &mut page, &prior);
    record_orphan_identity(&empty, &mut page, &fresh);
    scan_merge_history(&mut history, page);
    let kept = scan_history_contains(&history, &prior);
    let added = scan_history_contains(&history, &fresh);
    let untouched = scan_history_contains(&history, &other);
    proof {
        reveal_strlit("prior");
        reveal_strlit("accepted");
        reveal_strlit("unseen");
    }
    assert(kept && added && !untouched); // checks scan_merge_history_rule as scan-merge-history with p_rows::check_scan_merge_history in orphan_page_checks_precede_every_catalog_write
}

pub fn check_scan_token() {
    proof {
        reveal_strlit("");
        reveal_strlit("\u{0085}");
        assert(""@.len() == 0) by (compute);
        assert("\u{0085}"@.len() == 1 && "\u{0085}"@[0] == '\u{0085}') by (compute);
        assert(('\u{0085}' as u32) == 133);
    }
    let clean = scan_token_has_control("");
    let c1 = scan_token_has_control("\u{0085}");
    assert(!clean && c1); // checks scan_token_text_rule as scan-token-text with p_rows::check_scan_token in orphan_tokens_bind_to_history_before_catalog_writes
}

pub fn check_start_admission(entries: &[u64]) {
    let cursor = start_admission(entries);
    assert(admission_page(cursor) == entries@ && admitted_entries(cursor) == 0); // checks start_admission_rule as admission-start with p_rows::check_start_admission in orphan_page_checks_precede_every_catalog_write
}

pub fn check_next_admission(cursor: &AdmissionCursor<'_, u64>) {
    let entry = next_admission(cursor);
    if let Some(entry) = entry {
        assert(admitted_entries(*cursor) < admission_page(*cursor).len());
        assert(*entry == admission_page(*cursor)[admitted_entries(*cursor) as int]); // checks next_admission_rule as admission-next with p_rows::check_next_admission in orphan_page_checks_precede_every_catalog_write
    } else {
        assert(admitted_entries(*cursor) >= admission_page(*cursor).len());
    }
}

pub fn check_record_admission(cursor: AdmissionCursor<'_, u64>, refusal: u64) {
    let ghost before = cursor;
    let accepted = record_admission::<u64, u64>(cursor, Ok(()));
    if let Ok(cursor) = accepted {
        assert(admission_page(cursor) == admission_page(before));
        assert(admitted_entries(before) < admission_page(before).len() ==> admitted_entries(cursor) == admitted_entries(before) + 1); // checks record_admission_rule as admission-record with p_rows::check_record_admission in orphan_page_checks_precede_every_catalog_write
    }
    let page: &[u64] = &[11u64, 22u64];
    let first = start_admission(page);
    let refused = record_admission(first, Err(refusal));
    assert(refused is Err && refused->Err_0 == refusal);
}

pub fn check_scan_checkpoint() {
    let entries: &[u64] = &[11u64, 22u64];
    assert(entries@.len() == 2 && entries@[0] == 11 && entries@[1] == 22);
    let cursor = start_admission(entries);
    let first = next_admission(&cursor);
    assert(first == Some(&11u64));
    let after_first = record_admission::<u64, u64>(cursor, Ok(()));
    let Ok(cursor) = after_first else { proof { assert(false); } return; };
    let second = next_admission(&cursor);
    assert(second == Some(&22u64));
    let premature = scan_checkpoint(cursor, 71u64, Some("opaque/next".to_owned()), 2);
    assert(premature == Err(71u64)); // checks scan_checkpoint_rule as scan-checkpoint with p_rows::check_scan_checkpoint in orphan_page_checks_precede_every_catalog_write

    let cursor = start_admission(entries);
    let Ok(cursor) = record_admission::<u64, u64>(cursor, Ok(())) else { proof { assert(false); } return; };
    let Ok(cursor) = record_admission::<u64, u64>(cursor, Ok(())) else { proof { assert(false); } return; };
    let none = next_admission(&cursor);
    assert(none is None);
    let ready = scan_checkpoint(cursor, 71u64, Some("opaque/next".to_owned()), 2);
    assert(match ready {
        Ok(ScanCheckpoint::Advance { count, cursor: token, pages }) =>
            count == 2 && token@ == "opaque/next"@ && pages == 2,
        _ => false,
    });
    let empty = start_admission::<u64>(&[]);
    let finished = scan_checkpoint(empty, 71u64, None, 5);
    assert(finished == Ok(ScanCheckpoint::Reset { count: 0 }));
}

} // verus!
