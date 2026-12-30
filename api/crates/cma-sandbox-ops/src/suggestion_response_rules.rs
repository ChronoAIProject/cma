//! Qualification and projection of the provider's suggestion response.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suggestion_response_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(crate) use proof;
}

#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Content<'a> {
    pub kind: Option<&'a str>,
    pub text: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Output<'a> {
    pub kind: Option<&'a str>,
    pub role: Option<&'a str>,
    pub content: Option<&'a [Content<'a>]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Usage<'a> {
    pub model: Option<&'a str>,
    pub currency: Option<&'a str>,
    pub amount: Option<(&'a str, u64)>,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Generation<'a> {
    pub text: &'a str,
    pub model: Option<&'a str>,
    pub cost: Option<&'a str>,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// The only output item eligible to supply content is the unique message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_message_rule(items, result)))]
pub fn select_message(items: &[Output<'_>]) -> Option<usize> {
    proof! { reveal_strlit("message"); reveal_strlit("reasoning"); }
    let mut index = 0;
    let mut selected: Option<usize> = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= items.len(),
            message_prefix(items@, index as int, selected),
        decreases items.len() - index
    ))]
    while index < items.len() {
        let kind = items[index].kind;
        if kind == Some("message") {
            if selected.is_some() {
                proof! {
                    let previous = selected.unwrap();
                    assert(items@[previous as int].kind.unwrap()@ == "message"@);
                    assert(items@[index as int].kind.unwrap()@ == "message"@);
                    assert forall|i: usize| !(#[trigger] message_prefix(items@, items@.len() as int, Some(i))) by {
                        if message_prefix(items@, items@.len() as int, Some(i)) {
                            let repeated = if i == previous { index } else { previous };
                            assert(items@[repeated as int].kind.unwrap()@ == "reasoning"@);
                        }
                    }
                }
                return None;
            }
            selected = Some(index);
        } else if kind != Some("reasoning") {
            proof! {
                assert forall|i: usize| !(#[trigger] message_prefix(items@, items@.len() as int, Some(i))) by {
                    if message_prefix(items@, items@.len() as int, Some(i)) {
                        assert(items@[index as int].kind.is_some());
                    }
                }
            }
            return None;
        }
        index += 1;
    }
    proof! {
        if selected.is_none() {
            assert forall|candidate: usize| !(#[trigger] message_prefix(items@, items@.len() as int, Some(candidate))) by {
                if message_prefix(items@, items@.len() as int, Some(candidate)) {
                    assert(items@[candidate as int].kind.unwrap()@ == "reasoning"@);
                    assert(items@[candidate as int].kind.unwrap()@ == "message"@);
                }
            }
        }
    }
    selected
}

// Rule — Parse only an existing amount of at most 32 UTF-8 bytes in USD.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_cost_parse_rule(currency, amount, result)))]
pub fn suggestion_cost_text<'a>(currency: Option<&str>, amount: Option<&'a str>) -> Option<&'a str> {
    proof! { reveal_strlit("USD"); }
    let amount = amount?;
    if currency == Some("USD") && amount.as_bytes().len() <= 32 {
        Some(amount)
    } else {
        None
    }
}

// Rule — Keep the exact amount text only when its binary64 value is finite and nonnegative.
// IEEE 754 binary64 uses bit 63 for sign, bits 62..52 for exponent, and bits 51..0 for fraction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_cost_value_rule(currency, observation, result)))]
pub fn suggestion_cost_value<'a>(
    currency: Option<&str>,
    observation: Option<(&'a str, u64)>,
) -> Option<&'a str> {
    let (text, bits) = observation?;
    let text = suggestion_cost_text(currency, Some(text))?;
    let nonnegative_finite = bits < 0x7ff0_0000_0000_0000;
    let negative_zero = bits == 0x8000_0000_0000_0000;
    if nonnegative_finite || negative_zero {
        Some(text)
    } else {
        None
    }
}

/// Admit one completed response and carry the exact qualified text and usage.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_response_rule(status, error_null, items, usage, result)))]
pub fn qualify_response<'a>(
    status: Option<&str>,
    error_null: bool,
    items: Option<&[Output<'a>]>,
    usage: Usage<'a>,
) -> Option<Generation<'a>> {
    proof! {
        reveal_strlit("completed");
        reveal_strlit("assistant");
        reveal_strlit("output_text");
        reveal_strlit("USD");
    }
    if status != Some("completed") || !error_null {
        return None;
    }
    let items = items?;
    let selected = select_message(items)?;
    proof! {
        reveal_strlit("message");
        reveal_strlit("reasoning");
        assert forall|i: usize| #[trigger] message_prefix(items@, items@.len() as int, Some(i)) implies i == selected by {
            if i != selected {
                assert(items@[i as int].kind.unwrap()@ == "reasoning"@);
                assert(items@[i as int].kind.unwrap()@ == "message"@);
            }
        }
    }
    let message = items[selected];
    if message.role != Some("assistant") {
        return None;
    }
    let content = message.content?;
    if content.len() != 1 || content[0].kind != Some("output_text") {
        return None;
    }
    let text = content[0].text?;
    if text.as_bytes().len() > 4096 {
        return None;
    }
    let model = match usage.model {
        Some(model) if model.as_bytes().len() <= 128 => Some(model),
        _ => None,
    };
    let cost = suggestion_cost_value(usage.currency, usage.amount);
    proof! { assert(candidate(items@, selected)); }
    Some(Generation {
        text,
        model,
        cost,
        input_tokens: usage.input_tokens,
        cached_input_tokens: usage.cached_input_tokens,
        output_tokens: usage.output_tokens,
    })
}
