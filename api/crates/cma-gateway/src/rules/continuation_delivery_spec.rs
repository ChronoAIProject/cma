verus! {

pub open spec fn continuation_delivery_plan_rule(
    target: &str, notification: &str, text: &str, result: ContinuationDelivery,
) -> bool {
    &&& (result.target_prefix@, result.target@, result.target_suffix@)
        == ("/v1/reply-targets/"@, target@, "/messages"@)
    &&& (result.idempotency_header@, result.idempotency_prefix@, result.notification@)
        == ("idempotency-key"@, "actor-login:"@, notification@)
    &&& (result.text_field@, result.text@) == ("text"@, text@)
}

pub open spec fn continuation_receipt_fields_rule(result: (&str, &str)) -> bool {
    (result.0@, result.1@) == ("delivery"@, "outcome"@)
}

pub open spec fn continuation_confirmed_receipt_rule<T>(
    outcome: Option<&str>, receipt: T, result: Option<T>,
) -> bool {
    match result {
        Some(value) => value == receipt && (outcome matches Some(tag) && tag@ == "confirmed"@),
        None => !(outcome matches Some(tag) && tag@ == "confirmed"@),
    }
}

}
