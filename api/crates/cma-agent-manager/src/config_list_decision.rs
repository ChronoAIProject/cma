//! Exact token boundaries for comma-separated startup settings.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_list_decision_spec.rs");

use crate::config_token_order::sorted_unique_config_tokens;
use crate::scalar_config_decision::{service_id_count_valid, service_id_token_valid};

// Rule — Split at literal commas and preserve every field, including empty ones.
#[allow(clippy::while_let_loop, reason = "Verus needs an explicit exhaustion witness")]
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures config_comma_fields_rule(raw, parts@)))]
pub fn config_comma_fields(raw: &str) -> Vec<String> {
    let mut chars = raw.chars();
    let mut fields = Vec::new();
    let mut field = String::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut seen = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= seen <= raw@.len(),
            chars.remaining() == raw@.skip(seen),
            comma_terminated_fields(fields@) + field@ =~= raw@.take(seen),
            !field@.contains(','),
            forall|i: int| 0 <= i < fields.len() ==> !(#[trigger] fields@[i])@.contains(','),
        ensures seen == raw@.len(),
        decreases chars.remaining().len(),
    ))]
    loop {
        let Some(ch) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(chars.remaining().len() == 0); }
            break;
        };
        if ch == ',' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost previous = fields@; }
            fields.push(field);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(comma_terminated_fields, 2);
                assert(fields@.drop_last() =~= previous);
            }
            field = String::new();
        } else {
            field.push(ch);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(ch == raw@[seen]);
            assert(raw@.take(seen + 1) =~= raw@.take(seen).push(ch));
            assert(chars.remaining() =~= raw@.skip(seen + 1));
            seen = seen + 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost previous = fields@; }
    fields.push(field);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(comma_terminated_fields, 2);
        assert(fields@.drop_last() =~= previous);
        assert(comma_terminated_fields(fields@) =~= raw@.push(','));
    }
    fields
}

// Rule — Remove only Unicode White_Space at either end and discard an empty field.
#[allow(clippy::while_let_loop, reason = "Verus needs an explicit exhaustion witness")]
#[cfg_attr(verus_keep_ghost, verus_spec(token => ensures config_nonblank_rule(raw, token)))]
pub fn config_nonblank(raw: &str) -> Option<String> {
    let mut chars = raw.chars();
    let mut token = String::new();
    let mut trailing = String::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut low = 0int; let ghost mut high = 0int; let ghost mut index = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= low <= high <= index <= raw@.len(),
            chars.remaining() == raw@.skip(index),
            token@ == raw@.subrange(low, high),
            trailing@ == raw@.subrange(high, index),
            config_whitespace(raw@, 0, low),
            config_whitespace(raw@, high, index),
            (token@.len() == 0) ==> low == index && high == index,
            token@.len() > 0 ==> !raw@[low].is_whitespace() && !raw@[high - 1].is_whitespace(),
        ensures index == raw@.len(),
        decreases chars.remaining().len(),
    ))]
    loop {
        let Some(ch) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(chars.remaining().len() == 0); }
            break;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(raw@[index] == ch); }
        if ch.is_whitespace() {
            if token.is_empty() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { low = index + 1; high = index + 1; }
            } else {
                trailing.push(ch);
            }
        } else {
            token.push_str(&trailing);
            token.push(ch);
            trailing.clear();
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { high = index + 1; }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(chars.remaining() =~= raw@.skip(index + 1));
            assert(token@ =~= raw@.subrange(low, high));
            assert(trailing@ =~= raw@.subrange(high, index + 1));
            index = index + 1;
        }
    }
    if token.is_empty() {
        None
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(raw@.subrange(low, high).len() == token@.len()); }
        Some(token)
    }
}

// Rule — Return the trimmed nonempty fields of the raw setting, in input order.
#[cfg_attr(verus_keep_ghost, verus_spec(tokens =>
    ensures config_tokens_rule(raw, tokens@),
))]
pub fn config_tokens(raw: &str) -> Vec<String> {
    let fields = config_comma_fields(raw);
    if raw.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(comma_terminated_fields, 3);
            reveal_with_fuel(filtered_config_fields, 2);
            assert(raw@.len() == 0);
            assert(comma_terminated_fields(fields@).len() == 1);
            assert(comma_terminated_fields(fields@.drop_last()).len() == 0);
            if fields.len() > 1 {
                assert(comma_terminated_fields(fields@.drop_last()).len() >= 1);
            }
            assert(fields@.last()@.len() == 0);
            assert(trimmed_config_token(fields@.last()@, None));
            assert(filtered_config_fields(fields@, Seq::empty()));
        }
        return Vec::new();
    }
    let mut tokens = Vec::new();
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= fields.len(),
            config_comma_fields_rule(raw, fields@),
            filtered_config_fields(fields@.take(position as int), tokens@),
        decreases fields.len() - position,
    ))]
    while position < fields.len() {
        let field = fields[position].as_str();
        let token = config_nonblank(field);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior = tokens@; let ghost observed = token; }
        if let Some(token) = token {
            tokens.push(token);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = fields@.take(position as int);
            let next = fields@.take(position + 1);
            assert(next.drop_last() =~= prefix);
            assert(next.last() == fields@[position as int]);
            reveal_with_fuel(filtered_config_fields, 2);
            if observed is None {
                assert(tokens@ == prior && trimmed_config_token(next.last()@, None));
            } else {
                assert(tokens@.drop_last() =~= prior);
                assert(tokens@.last() == observed->0);
                assert(trimmed_config_token(next.last()@, Some(tokens@.last())));
            }
            assert(filtered_config_fields(next, tokens@));
        }
        position += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(fields@.take(position as int) =~= fields@); }
    tokens
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ServiceList<'a> {
    Invalid(&'a str),
    Count,
    Valid(Vec<&'a str>),
}

// Rule — Return the first invalid service, or all distinct valid services in byte order with a 1–64 count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_list_rule(tokens@, result)))]
pub fn service_list<'a>(tokens: &[&'a str]) -> ServiceList<'a> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= tokens.len(),
            forall|i: int| 0 <= i < index ==> service_token_accepted((#[trigger] tokens@[i])),
        decreases tokens.len() - index,
    ))]
    while index < tokens.len() {
        let token = tokens[index];
        if !service_id_token_valid(token.as_bytes()) {
            return ServiceList::Invalid(token);
        }
        index += 1;
    }
    let distinct = sorted_unique_config_tokens(tokens);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use crate::config_token_order::{config_token_less, config_token_precedes_at};
        use vstd::string::StringSliceAdditionalSpecFns;

        proof fn lemma_strict_token_count(tokens: Seq<&str>)
            requires tokens_strictly_ascending(tokens),
            ensures token_values(tokens).len() == tokens.len(),
        {
            let values = tokens.map_values(|value: &str| value.spec_bytes());
            assert forall|i: int, j: int| #![trigger values[i], values[j]]
                0 <= i < values.len() && 0 <= j < values.len() && i != j
                implies values[i] != values[j] by {
                assert(values[i] == tokens[i].spec_bytes());
                assert(values[j] == tokens[j].spec_bytes());
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                assert(config_token_less(tokens[lo].spec_bytes(), tokens[hi].spec_bytes()));
                let cut = choose|cut: int| #[trigger] config_token_precedes_at(values[lo], values[hi], cut);
                assert(values[lo] != values[hi]);
            };
            values.unique_seq_to_set();
        }
        lemma_strict_token_count(distinct@);
    }
    if !service_id_count_valid(distinct.len()) {
        return ServiceList::Count;
    }
    ServiceList::Valid(distinct)
}
