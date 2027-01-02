use cma_core_store::stored_value::rules::StoredValue;
use cma_core_store::work_schema::checkpoint_capture_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_checkpoint_fields_list() {
        let empty = historical_checkpoint_keys(&[]);
        let single = historical_checkpoint_keys(&["generation"]);
        let complete = historical_checkpoint_keys(&["operation_id", "generation", "requested_at"]);
        let bad_last = historical_checkpoint_keys(&["generation", "requested_at", "capture_id"]);
        let bad_first = historical_checkpoint_keys(&["capture_id", "generation", "requested_at"]);
        assert(empty && single && complete && !bad_last && !bad_first); // checks historical_checkpoint_keys_rule with checkpoint_capture_client::check_checkpoint_fields_list in checkpoint_capture::historical_capture_requires_exact_authority
    }

    pub fn check_fields() {
        let empty = checkpoint_field_collision(false, false);
        let started = checkpoint_field_collision(false, true);
        assert(!empty && started); // checks checkpoint_field_collision_rule as checkpoint-capture-fields with checkpoint_capture_client::check_fields in checkpoint_capture::historical_capture_requires_exact_authority
        let known = historical_checkpoint_key("writer_resume_generation");
        let unknown = historical_checkpoint_key("capture_id");
        assert(known && !unknown); // checks checkpoint_key_rule as checkpoint-capture-key with checkpoint_capture_client::check_fields in checkpoint_capture::historical_capture_requires_exact_authority
    }

    pub fn check_generations() {
        let zero = checkpoint_number_from_signed(Some(0));
        let negative = checkpoint_number_from_signed(Some(-1));
        assert(zero == Some(0u64) && negative is None); // checks checkpoint_number_rule as checkpoint-capture-number with checkpoint_capture_client::check_generations in checkpoint_capture::historical_capture_requires_exact_authority
        let below = retained_checkpoint_generation(Some(3), Some(4));
        let at = retained_checkpoint_generation(Some(4), Some(4));
        let zero = retained_checkpoint_generation(Some(0), Some(4));
        assert(below == Some(3u64) && at is None && zero is None); // checks checkpoint_generation_rule as checkpoint-capture-generation with checkpoint_capture_client::check_generations in checkpoint_capture::historical_capture_requires_exact_authority
        let missing = checkpoint_resume_generation(None);
        let malformed = checkpoint_resume_generation(Some(None));
        let present = checkpoint_resume_generation(Some(Some(2)));
        assert(missing == Some(0u64) && malformed is None && present == Some(2u64)); // checks checkpoint_resume_rule as checkpoint-capture-resume with checkpoint_capture_client::check_generations in checkpoint_capture::historical_capture_requires_exact_authority
        let initial = checkpoint_has_writer_hold(0);
        let later = checkpoint_has_writer_hold(1);
        assert(!initial && later); // checks checkpoint_suffix_rule as checkpoint-capture-suffix with checkpoint_capture_client::check_generations in checkpoint_capture::historical_capture_requires_exact_authority
    }

    pub fn check_text_identity() {
        let exact = checkpoint_identity_matches("capture", "capture");
        let other = checkpoint_identity_matches("capture ", "capture");
        assert(exact && !other); // checks checkpoint_identity_rule as checkpoint-capture-identity with checkpoint_capture_client::check_text_identity in checkpoint_capture::historical_capture_requires_exact_authority
    }

    pub fn malformed_checkpoint_capture_is_a_refusal() {
        let missing_lifecycle = checkpoint_capture_source::<u64>(None);
        let missing_capture = checkpoint_capture_source::<u64>(Some((Some(13), StoredValue::Absent)));
        let malformed = checkpoint_capture_source::<u64>(Some((Some(13), StoredValue::Malformed)));
        let unknown_bound = checkpoint_capture_source(Some((None, StoredValue::Present(17u64))));
        let present = checkpoint_capture_source(Some((Some(13), StoredValue::Present(19u64))));
        assert(missing_lifecycle == Ok(None) && missing_capture == Ok(None) && (malformed matches Err(error) && error@ == "invalid historical checkpoint capture authority"@) && unknown_bound == Ok(Some((None,17))) && present == Ok(Some((Some(13),19)))); // checks checkpoint_capture_source_result with checkpoint_capture_client::malformed_checkpoint_capture_is_a_refusal in checkpoint_capture::checkpoint_capture_distinguishes_absence_from_malformed_documents
    }
}
