use cma_usage::{
    allocated_transport_rules::allocated_wire_uuid_byte,
    completeness_delivery_rules::*,
    usage_outbox_rules::{decimal_digits, decimal_prefix, outbox_decimal_rule},
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub open spec fn receipt_uuid_bytes() -> Seq<u8> {
    seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-',
        b'4', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0',
        b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'1']
}

proof fn known_uuid(id: &str)
    requires id.spec_bytes() == receipt_uuid_bytes(),
    ensures
        id.spec_bytes().len() == 36,
        forall |i: int| 0 <= i < 36 ==> #[trigger] allocated_wire_uuid_byte(i, id.spec_bytes()[i]),
{
    assert forall |i: int| 0 <= i < 36 implies #[trigger] allocated_wire_uuid_byte(i, id.spec_bytes()[i]) by {
        assert(id.spec_bytes()[i] == if i == 8 || i == 13 || i == 18 || i == 23 {
            b'-'
        } else if i == 14 { b'4' } else if i == 35 { b'1' } else { b'0' });
    }
}

proof fn positive_timestamp(one: &str)
    requires one.spec_bytes() == seq![b'1'],
    ensures !outbox_decimal_rule(one.spec_bytes(), None), decimal_prefix(one.spec_bytes()) == 1,
{
    let bytes = one.spec_bytes();
    assert(decimal_prefix(Seq::<u8>::empty()) == 0) by (compute);
    assert(bytes.drop_last() =~= Seq::<u8>::empty());
    reveal_with_fuel(decimal_prefix, 2);
    assert(decimal_prefix(bytes) == 1);
    assert forall |offset: int| 0 <= offset <= 1
        implies #[trigger] decimal_prefix(bytes.take(offset)) <= i64::MAX by {
        if offset == 0 {
            assert(bytes.take(offset) =~= Seq::<u8>::empty());
        } else {
            assert(offset == 1);
            assert(bytes.take(offset) =~= bytes);
        }
    }
    assert(decimal_digits(bytes, 1));
}

pub fn receipt_requires_exact_statement_and_persisted_custody(id: &str, one: &str)
    requires id.spec_bytes() == receipt_uuid_bytes(), one.spec_bytes() == seq![b'1'],
{
    proof { known_uuid(id); positive_timestamp(one); reveal_strlit("persisted"); reveal_strlit("unknown"); }
    let receipt = CompletenessReceiptFields {
        statement: "statement", receipt: id, digest: "digest", accepted_at: one, custody: "persisted",
    };
    let invalid = CompletenessReceiptFields { custody: "unknown", ..receipt };
    let accepted = completeness_receipt_custody(&receipt, "statement", "digest");
    let refused = completeness_receipt_custody(&invalid, "statement", "digest");
    assert(accepted && !refused); // checks completeness_receipt_custody_rule as completeness_receipt_custody with completeness_delivery_rules::receipt_requires_exact_statement_and_persisted_custody in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn page_keeps_the_exact_namespace_cursor_and_bounds() {
    let enabled = completeness_delivery_page(true, "namespace", "previous");
    let disabled = completeness_delivery_page(false, "namespace", "previous");
    assert((enabled matches Some(page) && page.namespace@ == "namespace"@ && page.after@ == "previous"@ && page.separator == "/" && page.upper_suffix == "0" && page.limit == 32) && disabled.is_none()); // checks completeness_delivery_page_rule as completeness_delivery_page with completeness_delivery_rules::page_keeps_the_exact_namespace_cursor_and_bounds in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn a_key_must_contain_its_actual_namespace_prefix(
    stored: &str, wrong: &str, prefix: &str, id: &str,
)
    requires
        id.spec_bytes() == receipt_uuid_bytes(),
        stored.spec_bytes() == prefix.spec_bytes() + id.spec_bytes(),
        wrong.spec_bytes() != prefix.spec_bytes() + id.spec_bytes(),
{
    proof { known_uuid(id); }
    let accepted = completeness_scoped_id(stored, prefix, id);
    let refused = completeness_scoped_id(wrong, prefix, id);
    assert(accepted && !refused); // checks completeness_scoped_id_rule as completeness_scoped_id with completeness_delivery_rules::a_key_must_contain_its_actual_namespace_prefix in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn deadline_preserves_the_signed_clock_and_detects_overflow() {
    let ordinary = completeness_deadline(500, COMPLETENESS_LEASE_MS);
    let last = completeness_deadline(i64::MAX - 1, 1);
    let overflow = completeness_deadline(i64::MAX, 1);
    assert(ordinary == Some(120500) && last == Some(i64::MAX) && overflow.is_none()); // checks completeness_deadline_rule as completeness_deadline with completeness_delivery_rules::deadline_preserves_the_signed_clock_and_detects_overflow in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn finish_keeps_receipt_hold_and_retry_bounds() {
    let accepted = completeness_delivery_finish(CompletenessDeliveryOutcome::Accepted(7u64));
    let retry_low = completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Retry(0));
    let retry_high = completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Retry(u64::MAX));
    let wait = completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::WaitForPredecessor(12));
    let hold = completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Hold);
    let seal = completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::HoldStream);
    assert((accepted matches CompletenessFinish::Accept(value) && value == 7) && (retry_low matches CompletenessFinish::DueAfter { delay, release } && delay == 1000 && !release) && (retry_high matches CompletenessFinish::DueAfter { delay, release } && delay == 3600000 && !release) && (wait matches CompletenessFinish::DueAfter { delay, release } && delay == 12000 && release) && hold is Hold && seal is HoldStream); // checks completeness_delivery_finish_rule as completeness_delivery_finish with completeness_delivery_rules::finish_keeps_receipt_hold_and_retry_bounds in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn claim_generation_requires_a_signed_successor() {
    let next = completeness_next_generation(Some(4));
    let overflow = completeness_next_generation(Some(i64::MAX));
    let missing = completeness_next_generation(None);
    assert(next == Some(5) && overflow.is_none() && missing.is_none()); // checks completeness_next_generation_rule as completeness_next_generation with completeness_delivery_rules::claim_generation_requires_a_signed_successor in completeness_delivery::keeps_completeness_delivery_boundaries
}

pub fn only_an_absent_stream_defaults_to_unrestricted() {
    let absent = completeness_stream_restriction(None);
    let malformed = completeness_stream_restriction(Some(None));
    let open = completeness_stream_restriction(Some(Some(false)));
    let held = completeness_stream_restriction(Some(Some(true)));
    assert(absent == Some(false) && malformed.is_none() && open == Some(false) && held == Some(true)); // checks completeness_stream_restriction_rule as completeness_stream_restriction with completeness_delivery_rules::only_an_absent_stream_defaults_to_unrestricted in completeness_delivery::keeps_completeness_delivery_boundaries
}
}
