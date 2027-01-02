use cma_sandbox_domain::background_checkpoint_validation::*;
use vstd::prelude::*;

verus! {

pub fn check_background_capture_owner() {
    proof { reveal_strlit("sandbox"); reveal_strlit("capture"); reveal_strlit("other"); }
    let valid = background_capture_owner("sandbox", "sandbox", 4, 4, "capture", "capture");
    let owner = background_capture_owner("other", "sandbox", 4, 4, "capture", "capture");
    let future = background_capture_owner("sandbox", "sandbox", 5, 4, "capture", "capture");
    let capture = background_capture_owner("sandbox", "sandbox", 4, 4, "other", "capture");
    assert(valid && !owner && !future && !capture); // checks background_capture_owner_rule with background_checkpoint_validation_client::check_background_capture_owner in background_checkpoint_validation::background_checkpoint_keeps_owner_epoch_lease_and_generation
}

pub fn check_background_capture_work() {
    proof { reveal_strlit("worker"); reveal_strlit(" "); }
    let absent = background_capture_work(Some(0), Some(0), 2, None);
    let valid = background_capture_work(Some(0), Some(0), 2, Some(("worker", 1, Some(0))));
    let started = background_capture_work(None, Some(0), 2, None);
    let ready = background_capture_work(Some(0), None, 2, None);
    let next = background_capture_work(Some(0), Some(0), 0, None);
    let holder = background_capture_work(Some(0), Some(0), 2, Some((" ", 1, Some(0))));
    let zero = background_capture_work(Some(0), Some(0), 2, Some(("worker", 0, Some(0))));
    let same = background_capture_work(Some(0), Some(0), 2, Some(("worker", 2, Some(0))));
    let expiry = background_capture_work(Some(0), Some(0), 2, Some(("worker", 1, None)));
    assert(absent && valid && !started && !ready && !next && !holder && !zero && !same && !expiry); // checks background_capture_work_rule with background_checkpoint_validation_client::check_background_capture_work in background_checkpoint_validation::background_checkpoint_keeps_owner_epoch_lease_and_generation
}

pub fn check_background_capture_generation() {
    let absent = background_capture_generation(None);
    let zero = background_capture_generation(Some(0));
    let exact = background_capture_generation(Some(1));
    assert(absent.is_none() && zero.is_none() && exact == Some(1u64)); // checks background_capture_generation_rule with background_checkpoint_validation_client::check_background_capture_generation in background_checkpoint_validation::background_checkpoint_keeps_owner_epoch_lease_and_generation
}

pub fn check_background_capture_flags() {
    let pending = background_capture_flags(false, false);
    let published = background_capture_flags(true, false);
    let cancelled = background_capture_flags(false, true);
    let both = background_capture_flags(true, true);
    assert(pending && published && cancelled && !both); // checks background_capture_flags_rule with background_checkpoint_validation_client::check_background_capture_flags in background_checkpoint_validation::background_checkpoint_needs_exact_view_ready_job_and_upload
}

pub fn check_background_capture_view() {
    proof { reveal_strlit("digest"); reveal_strlit("volume"); reveal_strlit("generation"); reveal_strlit("other"); }
    let view = ("digest", "volume", "generation");
    let pending = background_capture_view(view, view, false, None);
    let ready = background_capture_view(view, view, true, Some("volume"));
    let unbound = background_capture_view(view, view, true, None);
    let digest = background_capture_view(("other", "volume", "generation"), view, true, Some("volume"));
    let volume = background_capture_view(("digest", "other", "generation"), view, true, Some("volume"));
    let generation = background_capture_view(("digest", "volume", "other"), view, true, Some("volume"));
    assert(pending && ready && !unbound && !digest && !volume && !generation); // checks background_capture_view_rule with background_checkpoint_validation_client::check_background_capture_view in background_checkpoint_validation::background_checkpoint_needs_exact_view_ready_job_and_upload
}

pub fn check_background_capture_upload() {
    let absent = background_capture_upload(None);
    let pending = background_capture_upload(Some(false));
    let ready = background_capture_upload(Some(true));
    assert(!absent && !pending && ready); // checks background_capture_upload_rule with background_checkpoint_validation_client::check_background_capture_upload in background_checkpoint_validation::background_checkpoint_needs_exact_view_ready_job_and_upload
}

pub fn check_background_capture_publication() {
    let pending = background_capture_publication(false, false);
    let missing = background_capture_publication(true, false);
    let published = background_capture_publication(true, true);
    assert(pending && !missing && published); // checks background_capture_publication_rule with background_checkpoint_validation_client::check_background_capture_publication in background_checkpoint_validation::background_checkpoint_needs_exact_view_ready_job_and_upload
}

pub fn check_background_export_inputs() {
    let exact = background_export_inputs(Some(7u8), Some(4));
    let missing_snapshot = background_export_inputs::<u8>(None, Some(4));
    let missing_generation = background_export_inputs(Some(7u8), None);
    let zero_stays_for_lower_validator = background_export_inputs(Some(7u8), Some(0));
    assert(exact == Some((7u8, 4u64)) && missing_snapshot.is_none() && missing_generation.is_none() && zero_stays_for_lower_validator == Some((7u8, 0u64))); // checks background_export_inputs_rule with background_checkpoint_validation_client::check_background_export_inputs in background_checkpoint_validation::background_checkpoint_keeps_owner_epoch_lease_and_generation
}

}
