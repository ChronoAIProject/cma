use cma_documents::rules::{
    bucket_page, bucket_reply, fenced_delete_status, jitter_millis, legacy_attempts,
    retry_date_nanos, retry_field, storage_cache_decision, storage_deadline, storage_http_success,
    storage_http_outcome, storage_transport, StorageHttpOutcome, CredentialReplay, DocumentError, RetryField, StorageTransport,
};
use core::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn check_storage_transport() {
    let enabled = storage_transport(true);
    let disabled = storage_transport(false);
    assert(enabled == StorageTransport::Resilient && disabled == StorageTransport::Legacy); // checks storage_transport_result with storage_effects_client::check_storage_transport in storage_effects_boundary::storage_attempt_and_status_boundaries
}

pub fn check_storage_deadline() {
    let before = storage_deadline(Ordering::Less);
    let reached = storage_deadline(Ordering::Equal);
    let after = storage_deadline(Ordering::Greater);
    assert(before == Ok(()) && reached == Err(DocumentError::Unavailable) && after == Err(DocumentError::Unavailable)); // checks storage_deadline_result with storage_effects_client::check_storage_deadline in storage_effects_boundary::storage_attempt_and_status_boundaries
}

pub fn check_storage_http_success(status: u16) {
    let actual = storage_http_success(status);
    let below = storage_http_success(199);
    let none = storage_http_success(204);
    let edge = storage_http_success(299);
    let outside = storage_http_success(300);
    assert(actual == (200 <= status <= 299) && !below && none && edge && !outside); // checks storage_http_success_result with storage_effects_client::check_storage_http_success in storage_effects_boundary::storage_attempt_and_status_boundaries
}

pub fn check_legacy_attempts() {
    let attempts = legacy_attempts();
    assert(attempts[0] == CredentialReplay::Available && attempts[1] == CredentialReplay::Used); // checks legacy_attempts_result with storage_effects_client::check_legacy_attempts in storage_effects_boundary::storage_attempt_and_status_boundaries
}

pub fn check_fenced_delete_status() {
    let exact = fenced_delete_status(200);
    let no_body = fenced_delete_status(204);
    let absent = fenced_delete_status(404);
    assert(exact && !no_body && !absent); // checks fenced_delete_status_result with storage_effects_client::check_fenced_delete_status in storage_effects_boundary::fallback_listing_and_fenced_delete_boundaries
}

pub fn check_bucket_reply() {
    let accepted = bucket_reply(false);
    let refused = bucket_reply(true);
    assert(accepted == Ok(()) && refused == Err(DocumentError::Corrupt)); // checks bucket_reply_result with storage_effects_client::check_bucket_reply in storage_effects_boundary::fallback_listing_and_fenced_delete_boundaries
}

pub fn check_bucket_page(keys: Vec<String>) {
    let ghost before = keys@;
    let page = bucket_page(keys);
    let ghost continues = before.len() > 256;
    let ghost oversize = continues && vstd::utf8::encode_utf8(before[255]@).len() > 4096;
    assert(if oversize { page == Err(DocumentError::Corrupt) } else { page is Ok && page->Ok_0.0@ == before.take(if continues { 256 } else { before.len() as int }) && (page->Ok_0.1 is Some) == continues && (continues ==> page->Ok_0.1->Some_0@ == before[255]@) }); // checks bucket_page_result with storage_effects_client::check_bucket_page in storage_effects_boundary::fallback_listing_and_fenced_delete_boundaries
}

pub fn check_storage_http_outcome() {
    let legacy = storage_http_outcome(StorageTransport::Legacy, CredentialReplay::Available, 503);
    let resilient = storage_http_outcome(StorageTransport::Resilient, CredentialReplay::Available, 503);
    let refresh = storage_http_outcome(StorageTransport::Resilient, CredentialReplay::Available, 401);
    let again = storage_http_outcome(StorageTransport::Resilient, CredentialReplay::Used, 401);
    let success = storage_http_outcome(StorageTransport::Legacy, CredentialReplay::Used, 299);
    assert(legacy == StorageHttpOutcome::Refuse { error: DocumentError::Unavailable, retryable: false } && resilient == StorageHttpOutcome::Refuse { error: DocumentError::Unavailable, retryable: true } && refresh == StorageHttpOutcome::Refresh(CredentialReplay::Used) && again == StorageHttpOutcome::Refuse { error: DocumentError::Unavailable, retryable: false } && success == StorageHttpOutcome::Accept); // checks storage_http_outcome_result with storage_effects_client::check_storage_http_outcome in storage_effects_boundary::storage_attempt_and_status_boundaries
}

pub fn check_retry_field() {
    let digits: [u8; 2] = [57, 57];
    let text: [u8; 3] = [84, 117, 101];
    let digit_slice = digits.as_slice();
    let text_slice = text.as_slice();
    assert(digit_slice@ =~= seq![57u8, 57u8]);
    assert(text_slice@ =~= seq![84u8, 117u8, 101u8]);
    assert(forall |i: int| 0 <= i < digit_slice@.len() ==> 48 <= #[trigger] digit_slice@[i] <= 57);
    assert(!(forall |i: int| 0 <= i < text_slice@.len() ==> 48 <= #[trigger] text_slice@[i] <= 57)) by {
        assert(text_slice@[0] == 84);
    }
    let seconds = retry_field(429, Some(digit_slice));
    let date = retry_field(429, Some(text_slice));
    let ignored = retry_field(503, Some(digit_slice));
    let missing = retry_field(429, None);
    assert(seconds == RetryField::Seconds && date == RetryField::Date && ignored == RetryField::Ignore && missing == RetryField::Ignore); // checks retry_field_result with storage_effects_client::check_retry_field in storage_effects_boundary::storage_retry_and_cache_clock_boundaries
}

pub fn check_retry_date_nanos(delta: u128) {
    let exact = retry_date_nanos(Ok(delta));
    let past = retry_date_nanos(Err(()));
    assert(exact == delta && past == 0); // checks retry_date_nanos_result with storage_effects_client::check_retry_date_nanos in storage_effects_boundary::storage_retry_and_cache_clock_boundaries
}

pub fn check_storage_cache_decision() {
    let exact = storage_cache_decision(None, 0, false, Ordering::Equal);
    let cooldown = storage_cache_decision(None, 0, false, Ordering::Less);
    let ahead = storage_cache_decision(Some(719_999_999_999), 3600, false, Ordering::Greater);
    let at_margin = storage_cache_decision(Some(720_000_000_000), 3600, false, Ordering::Greater);
    assert(exact == Ok((false, true)) && cooldown == Err(DocumentError::Unavailable) && ahead == Ok((true, true)) && at_margin == Ok((true, false))); // checks storage_cache_decision_result with storage_effects_client::check_storage_cache_decision in storage_effects_boundary::storage_retry_and_cache_clock_boundaries
}

pub fn check_jitter_millis() {
    let exact = jitter_millis(30_000);
    let capped = jitter_millis(u64::MAX as u128 + 1);
    assert(exact == 30_000 && capped == u64::MAX); // checks jitter_millis_result with storage_effects_client::check_jitter_millis in storage_effects_boundary::storage_retry_and_cache_clock_boundaries
}

}
