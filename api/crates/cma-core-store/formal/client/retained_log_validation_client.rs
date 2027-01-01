use cma_core_store::agent_log_segments::publication::rules::Coordinates;
use cma_core_store::agent_log_storage::publication_admission::rules::{exact_publication_receipt, Stored};
use cma_core_store::retained_log_validation::{
    retained_admission_record, retained_publication_record, PublicationRecordChecks,
};
use cma_core_store::rules::lower_hex_rule;
use vstd::prelude::*;

verus! {

fn valid_record_requires_result_digest_independently_of_fingerprint(
    incarnation: &[u8], result_width: usize,
)
    requires lower_hex_rule(incarnation@, true),
{
    let result = retained_publication_record(
        PublicationRecordChecks {
            version: 1, agent_digest: None, incarnation,
            agent: b"agent", key: b"key", appended_at: b"time",
            fingerprint: (true, 32), result_digest: (true, result_width),
            coordinates: Coordinates {
                expected_revision: 3, result_revision: 4, expected_sequence: 4, first: 5,
                last: 6, head_revision: 3, active_ordinal: 0, predecessor_present: false,
            },
            previous_seal: None,
        },
        30,
        || -> (matches: bool) ensures matches { true },
        || -> (parsed: bool) ensures parsed { true },
    );
    assert(result == (result_width == 32)); // checks retained_publication_record_rule with retained_log_validation_client::valid_record_requires_result_digest_independently_of_fingerprint in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn appended_and_admitted_are_independent<'a>(receipt: &Stored<'a>)
    requires exact_publication_receipt(receipt, true, true, true),
        receipt.request.appended_at@ == "append"@,
{
    proof { reveal_strlit("append"); reveal_strlit("admit"); reveal_strlit("wrong"); }
    let valid = retained_admission_record(receipt, "admit",
        |appended: &str, admitted: &str| -> (parsed: (bool, bool))
        ensures parsed == (appended@ == "append"@, admitted@ == "admit"@)
        { (appended == "append", admitted == "admit") });
    let bad_admitted = retained_admission_record(receipt, "wrong",
        |appended: &str, admitted: &str| -> (parsed: (bool, bool))
        ensures parsed == (appended@ == "append"@, admitted@ == "admit"@)
        { (appended == "append", admitted == "admit") });
    assert(valid && !bad_admitted); // checks retained_admission_record_rule with retained_log_validation_client::appended_and_admitted_are_independent in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

}
