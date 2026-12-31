use vstd::std_specs::iter::IteratorSpec;

verus! {
use crate::config_token_order::{token_values, tokens_strictly_ascending};
pub open spec fn comma_terminated_fields(fields: Seq<String>) -> Seq<char>
    decreases fields.len(),
{
    if fields.len() == 0 { Seq::empty() } else {
        comma_terminated_fields(fields.drop_last()) + fields.last()@ + seq![',']
    }
}

pub open spec fn config_comma_fields_rule(raw: &str, fields: Seq<String>) -> bool {
    fields.len() > 0 && comma_terminated_fields(fields) == raw@.push(',')
        && forall|i: int| 0 <= i < fields.len() ==> !(#[trigger] fields[i])@.contains(',')
}

pub open spec fn config_whitespace(text: Seq<char>, from: int, to: int) -> bool {
    forall|i: int| from <= i < to ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn config_nonblank_rule(raw: &str, token: Option<String>) -> bool {
    trimmed_config_token(raw@, token)
}

pub open spec fn trimmed_config_token(text: Seq<char>, token: Option<String>) -> bool {
    trimmed_config_text(text, match token { Some(value) => Some(value@), None => None })
}

pub open spec fn trimmed_config_text(text: Seq<char>, token: Option<Seq<char>>) -> bool {
    match token {
        None => config_whitespace(text, 0, text.len() as int),
        Some(value) => exists|low: int, high: int| #![trigger text.subrange(low, high)]
            0 <= low < high <= text.len()
            && config_whitespace(text, 0, low) && config_whitespace(text, high, text.len() as int)
            && !text[low].is_whitespace() && !text[high - 1].is_whitespace()
            && value == text.subrange(low, high),
    }
}

pub proof fn lemma_trimmed_config_text_unique(
    raw: Seq<char>, observed: Option<Seq<char>>, expected: Option<Seq<char>>,
)
    requires trimmed_config_text(raw, observed), trimmed_config_text(raw, expected),
    ensures observed == expected,
{
    match (observed, expected) {
        (None, None) => {},
        (Some(a), None) | (None, Some(a)) => {
            let (low, high) = choose|low: int, high: int| #![trigger raw.subrange(low, high)]
                0 <= low < high <= raw.len() && config_whitespace(raw, 0, low)
                && config_whitespace(raw, high, raw.len() as int)
                && !raw[low].is_whitespace() && !raw[high - 1].is_whitespace()
                && a == raw.subrange(low, high);
            assert(raw[low].is_whitespace());
        },
        (Some(a), Some(b)) => {
            let (lo_a, hi_a) = choose|lo: int, hi: int| #![trigger raw.subrange(lo, hi)]
                0 <= lo < hi <= raw.len() && config_whitespace(raw, 0, lo)
                && config_whitespace(raw, hi, raw.len() as int)
                && !raw[lo].is_whitespace() && !raw[hi - 1].is_whitespace()
                && a == raw.subrange(lo, hi);
            let (lo_b, hi_b) = choose|lo: int, hi: int| #![trigger raw.subrange(lo, hi)]
                0 <= lo < hi <= raw.len() && config_whitespace(raw, 0, lo)
                && config_whitespace(raw, hi, raw.len() as int)
                && !raw[lo].is_whitespace() && !raw[hi - 1].is_whitespace()
                && b == raw.subrange(lo, hi);
            if lo_a < lo_b { assert(raw[lo_a].is_whitespace()); }
            if lo_b < lo_a { assert(raw[lo_b].is_whitespace()); }
            if hi_a < hi_b { assert(raw[hi_b - 1].is_whitespace()); }
            if hi_b < hi_a { assert(raw[hi_a - 1].is_whitespace()); }
        },
    }
}

pub open spec fn filtered_config_fields(fields: Seq<String>, tokens: Seq<String>) -> bool
    decreases fields.len(),
{
    if fields.len() == 0 {
        tokens.len() == 0
    } else {
        let last = fields.last()@;
        (trimmed_config_token(last, None) && filtered_config_fields(fields.drop_last(), tokens))
        || (tokens.len() > 0 && trimmed_config_token(last, Some(tokens.last()))
            && filtered_config_fields(fields.drop_last(), tokens.drop_last()))
    }
}

pub open spec fn config_tokens_rule(raw: &str, tokens: Seq<String>) -> bool {
    (raw@.len() == 0 ==> tokens.len() == 0)
        && exists|fields: Seq<String>| #[trigger] comma_terminated_fields(fields) == raw@.push(',')
            && config_comma_fields_rule(raw, fields) && filtered_config_fields(fields, tokens)
}

pub open spec fn service_token_accepted(token: &str) -> bool {
    crate::scalar_config_decision::service_id_token_rule(vstd::utf8::encode_utf8(token@), true)
}

pub open spec fn service_list_rule(input: Seq<&str>, result: ServiceList) -> bool {
    let all_valid = forall|i: int| 0 <= i < input.len() ==>
        service_token_accepted((#[trigger] input[i]));
    let unique = token_values(input);
    match result {
        ServiceList::Invalid(token) =>
            exists|i: int| 0 <= i < input.len() && (#[trigger] input[i])@ == token@
              && !service_token_accepted(input[i])
              && forall|j: int| 0 <= j < i ==> service_token_accepted((#[trigger] input[j])),
        ServiceList::Count => all_valid && !(1 <= unique.len() <= 64),
        ServiceList::Valid(values) => all_valid && 1 <= unique.len() <= 64
            && token_values(values@) == unique && tokens_strictly_ascending(values@),
    }
}
}
