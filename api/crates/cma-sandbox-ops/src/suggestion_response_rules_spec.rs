use vstd::string::StringSliceAdditionalSpecFns;
use vstd::prelude::proof;

verus! {

pub open spec fn message_prefix(
    items: Seq<Output<'_>>,
    limit: int,
    selected: Option<usize>,
) -> bool {
    &&& (selected.is_some() ==> selected.unwrap() < limit)
    &&& forall|i: int| 0 <= i < limit ==> {
        let kind = (#[trigger] items[i]).kind;
        if selected.is_some() && i == selected.unwrap() {
            kind.is_some() && kind.unwrap()@ == "message"@
        } else {
            kind.is_some() && kind.unwrap()@ == "reasoning"@
        }
    }
}

pub open spec fn suggestion_message_rule(items: &[Output<'_>], result: Option<usize>) -> bool {
    match result {
        Some(index) => message_prefix(items@, items@.len() as int, Some(index)),
        None => !(exists|index: usize| #[trigger] message_prefix(items@, items@.len() as int, Some(index))),
    }
}

pub open spec fn admitted_text(item: Output<'_>) -> Option<&str> {
    if item.role.is_some() && item.role.unwrap()@ == "assistant"@
        && item.content.is_some() && item.content.unwrap()@.len() == 1
    {
        let content = item.content.unwrap()@[0];
        if content.kind.is_some() && content.kind.unwrap()@ == "output_text"@
            && content.text.is_some() && content.text.unwrap().spec_bytes().len() <= 4096
        {
            content.text
        } else {
            None
        }
    } else {
        None
    }
}

pub open spec fn bounded_text(value: Option<&str>, bytes: int) -> Option<&str> {
    if value.is_some() && value.unwrap().spec_bytes().len() <= bytes { value } else { None }
}

pub open spec fn usd_amount_text<'a>(currency: Option<&str>, amount: Option<&'a str>) -> Option<&'a str> {
    if currency.is_some() && currency.unwrap()@ == "USD"@ {
        bounded_text(amount, 32)
    } else {
        None
    }
}

pub open spec fn suggestion_cost_parse_rule(currency: Option<&str>, amount: Option<&str>, result: Option<&str>) -> bool {
    result == usd_amount_text(currency, amount)
}

pub open spec fn finite_nonnegative_binary64(bits: u64) -> bool {
    // The positive finite interval ends immediately before the all-ones exponent.
    // The negative half contributes only the encoding with zero exponent and fraction.
    bits <= 0x7fef_ffff_ffff_ffff || bits == 0x8000_0000_0000_0000
}

pub open spec fn suggestion_cost_value_rule<'a>(currency: Option<&str>, observation: Option<(&'a str, u64)>, result: Option<&'a str>) -> bool {
    match observation {
        Some((text, bits)) if finite_nonnegative_binary64(bits) => suggestion_cost_parse_rule(currency, Some(text), result),
        _ => result.is_none(),
    }
}

pub open spec fn exact_usage(usage: Usage<'_>, result: Generation<'_>) -> bool {
    &&& result.model == bounded_text(usage.model, 128)
    &&& suggestion_cost_value_rule(usage.currency, usage.amount, result.cost)
    &&& result.input_tokens == usage.input_tokens
    &&& result.cached_input_tokens == usage.cached_input_tokens
    &&& result.output_tokens == usage.output_tokens
}

pub open spec fn candidate(item: Seq<Output<'_>>, index: usize) -> bool {
    message_prefix(item, item.len() as int, Some(index)) && admitted_text(item[index as int]).is_some()
}

pub open spec fn suggestion_response_rule(
    status: Option<&str>,
    error_null: bool,
    items: Option<&[Output<'_>]>,
    usage: Usage<'_>,
    result: Option<Generation<'_>>,
) -> bool {
    let completed = error_null && status.is_some() && status.unwrap()@ == "completed"@;
    match result {
        None => !completed || items.is_none() ||
            !(exists|index: usize| #[trigger] candidate(items.unwrap()@, index)),
        Some(generation) => completed && items.is_some() && exact_usage(usage, generation) &&
            exists|index: usize| #[trigger] candidate(items.unwrap()@, index)
                && Some(generation.text) == admitted_text(items.unwrap()@[index as int]),
    }
}

}
