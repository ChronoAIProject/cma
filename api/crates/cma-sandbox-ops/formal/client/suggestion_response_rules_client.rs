use cma_sandbox_ops::suggestion_response_rules::{
    qualify_response, select_message, suggestion_cost_text, suggestion_cost_value, Content, Output, Usage,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
use cma_sandbox_ops::suggestion_response_rules::{candidate, message_prefix};

pub fn check_suggestion_message_rule(items: &[Output<'_>]) {
    let selected = select_message(items);
    if let Some(index) = selected {
        assert(index < items@.len() && items@[index as int].kind.unwrap()@ == "message"@);
        assert(forall|i: int| 0 <= i < items@.len() && i != index
            ==> (#[trigger] items@[i]).kind.is_some() && items@[i].kind.unwrap()@ == "reasoning"@);
    }
    proof { reveal_strlit("message"); reveal_strlit("reasoning"); }
    let reason = Output { kind: Some("reasoning"), role: None, content: None };
    let message = Output { kind: Some("message"), role: None, content: None };
    let two = [reason, message];
    assert(message_prefix(two@, 2, Some(1usize)));
    let exact = select_message(&two);
    assert(exact == Some(1usize)); // checks suggestion_message_rule with suggestion_response_rules_client::check_suggestion_message_rule in suggestion_envelope::suggestion_response_selects_the_unique_message
    let duplicate = [message, message];
    let refused = select_message(&duplicate);
    assert(refused.is_none());
}

pub fn check_suggestion_cost_parse_rule() {
    proof {
        reveal_strlit("USD");
        reveal_strlit("EUR");
        reveal_strlit("1.25");
        assert("1.25".spec_bytes().len() == 4) by (compute);
    }
    let qualified = suggestion_cost_text(Some("USD"), Some("1.25"));
    assert(qualified == Some("1.25"));
    let other_currency = suggestion_cost_text(Some("EUR"), Some("1.25"));
    assert(other_currency.is_none()); // checks suggestion_cost_parse_rule with suggestion_response_rules_client::check_suggestion_cost_parse_rule in suggestion_envelope::suggestion_cost_parse_rule
    let missing = suggestion_cost_text(Some("USD"), None);
    assert(missing.is_none());
}

pub fn check_suggestion_cost_value_rule() {
    proof {
        reveal_strlit("USD");
        reveal_strlit("-1");
        reveal_strlit("-0.00");
        reveal_strlit("inf");
        reveal_strlit("NaN");
        assert("-1".spec_bytes().len() == 2) by (compute);
        assert("-0.00".spec_bytes().len() == 5) by (compute);
    }
    let negative = suggestion_cost_value(Some("USD"), Some(("-1", 0xbff0_0000_0000_0000)));
    assert(negative.is_none()); // checks suggestion_cost_value_rule with suggestion_response_rules_client::check_suggestion_cost_value_rule in suggestion_envelope::suggestion_cost_value_rule
    let negative_zero = suggestion_cost_value(Some("USD"), Some(("-0.00", 0x8000_0000_0000_0000)));
    assert(negative_zero == Some("-0.00"));
    let infinity = suggestion_cost_value(Some("USD"), Some(("inf", 0x7ff0_0000_0000_0000)));
    assert(infinity.is_none());
    let nan = suggestion_cost_value(Some("USD"), Some(("NaN", 0x7ff8_0000_0000_0000)));
    assert(nan.is_none());
}

pub fn check_suggestion_response_rule(
    status: Option<&str>,
    error_null: bool,
    items: Option<&[Output<'_>]>,
    usage: Usage<'_>,
) {
    let result = qualify_response(status, error_null, items, usage);
    if let Some(output) = result {
        assert(output.input_tokens == usage.input_tokens);
        assert(output.cached_input_tokens == usage.cached_input_tokens); // checks suggestion_response_rule with suggestion_response_rules_client::check_suggestion_response_rule in suggestion_envelope::suggestion_response_preserves_text_usage_and_rejects_bad_envelopes
        assert(output.output_tokens == usage.output_tokens);
    }
    proof {
        reveal_strlit("completed");
        reveal_strlit("message");
        reveal_strlit("assistant");
        reveal_strlit("output_text");
        reveal_strlit("answer");
        reveal_strlit("model");
        reveal_strlit("1.25");
        reveal_strlit("USD");
    }
    let parts = [Content { kind: Some("output_text"), text: Some("answer") }];
    let output = [Output { kind: Some("message"), role: Some("assistant"), content: Some(&parts) }];
    proof {
        assert("answer".spec_bytes().len() == 6) by (compute);
        assert("model".spec_bytes().len() == 5) by (compute);
        assert("1.25".spec_bytes().len() == 4) by (compute);
        assert(candidate(output@, 0usize));
    }
    let usage = Usage {
        model: Some("model"),
        currency: Some("USD"),
        amount: Some(("1.25", 0x3ff4_0000_0000_0000)),
        input_tokens: Some(11),
        cached_input_tokens: Some(2),
        output_tokens: Some(7),
    };
    let valid = qualify_response(Some("completed"), true, Some(&output), usage);
    assert(valid.is_some());
    if let Some(generation) = valid {
        assert(generation.text@ == "answer"@);
        assert(generation.model.unwrap()@ == "model"@);
        assert(generation.cost.unwrap()@ == "1.25"@);
        assert(generation.input_tokens == Some(11u64));
        assert(generation.cached_input_tokens == Some(2u64));
        assert(generation.output_tokens == Some(7u64));
    }
    let refused = qualify_response(Some("completed"), false, Some(&output), usage);
    assert(refused.is_none());
}
}
