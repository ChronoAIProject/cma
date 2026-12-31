use crate::{
    allocated_transport_rules::allocated_wire_id_rule,
    usage_outbox_rules::{decimal_prefix, outbox_decimal_rule},
};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn completeness_receipt_custody_rule(
    receipt: &CompletenessReceiptFields<'_>, statement: &str, digest: &str, result: bool,
) -> bool {
    let accepted = receipt.accepted_at.spec_bytes();
    result == (receipt.statement@ == statement@ && receipt.digest@ == digest@
        && receipt.custody@ == "persisted"@
        && allocated_wire_id_rule(receipt.receipt.spec_bytes(), true)
        && !outbox_decimal_rule(accepted, None) && 0 < decimal_prefix(accepted))
}

pub open spec fn completeness_delivery_page_rule(
    enabled: bool, namespace: &str, after: &str, result: Option<CompletenessDeliveryPage<'_>>,
) -> bool {
    &&& result.is_some() == enabled
    &&& (result matches Some(page) ==> page.namespace@ == namespace@
        && page.after@ == after@ && page.separator == "/" && page.upper_suffix == "0" && page.limit == 32)
}

pub open spec fn completeness_scoped_id_rule(stored: &str, prefix: &str, statement: &str, result: bool) -> bool {
    result == (stored.spec_bytes() == prefix.spec_bytes() + statement.spec_bytes()
        && allocated_wire_id_rule(statement.spec_bytes(), true))
}

pub open spec fn completeness_deadline_rule(now: i64, delay: u32, result: Option<i64>) -> bool {
    let deadline = now as int + delay as int;
    match result {
        Some(signed) => signed as int == deadline,
        None => deadline > i64::MAX,
    }
}

pub open spec fn completeness_delivery_finish_rule<R>(
    outcome: CompletenessDeliveryOutcome<R>, result: CompletenessFinish<R>,
) -> bool {
    match (outcome, result) {
        (CompletenessDeliveryOutcome::Accepted(receipt), CompletenessFinish::Accept(actual)) =>
            receipt == actual,
        (CompletenessDeliveryOutcome::Retry(seconds), CompletenessFinish::DueAfter { delay, release }) =>
            !release && completeness_retry_delay_rule(seconds, delay),
        (CompletenessDeliveryOutcome::WaitForPredecessor(seconds), CompletenessFinish::DueAfter { delay, release }) =>
            release && completeness_retry_delay_rule(seconds, delay),
        (CompletenessDeliveryOutcome::Hold, CompletenessFinish::Hold) => true,
        (CompletenessDeliveryOutcome::HoldStream, CompletenessFinish::HoldStream) => true,
        _ => false,
    }
}

pub open spec fn completeness_retry_delay_rule(seconds: u64, millis: u32) -> bool {
    1000 <= millis <= 3_600_000
        && (seconds == 0 ==> millis == 1000)
        && (1 <= seconds <= 3600 ==> millis as int == seconds as int * 1000)
        && (seconds > 3600 ==> millis == 3_600_000)
}

pub open spec fn completeness_next_generation_rule(stored: Option<i64>, result: Option<i64>) -> bool {
    match result {
        Some(next) => stored matches Some(previous) && next as int == previous as int + 1,
        None => stored.is_none() || stored == Some(i64::MAX),
    }
}

pub open spec fn completeness_stream_restriction_rule(
    stored: Option<Option<bool>>, result: Option<bool>,
) -> bool {
    (stored.is_none() ==> result == Some(false))
        && (stored matches Some(held) ==> result == held)
}

}
