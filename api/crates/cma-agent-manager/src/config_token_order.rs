//! Lexical ordering for tokens returned from Manager settings.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_token_order_spec.rs");

// Rule — Compare bytes at the first difference, putting a proper prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(order =>
    ensures config_token_order_rule(left@, right@, order),
))]
pub fn compare_config_tokens(left: &[u8], right: &[u8]) -> Ordering {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(), index <= right.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        let a = left[index];
        let b = right[index];
        match a.cmp(&b) {
            Ordering::Less => {
                #[cfg(verus_keep_ghost)]
                proof! { assert(config_token_precedes_at(left@, right@, index as int)); }
                return Ordering::Less;
            }
            Ordering::Greater => {
                #[cfg(verus_keep_ghost)]
                proof! { assert(config_token_precedes_at(right@, left@, index as int)); }
                return Ordering::Greater;
            }
            Ordering::Equal => {}
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        if left.len() == right.len() {
            assert(left@ =~= right@);
        } else if left.len() < right.len() {
            assert(config_token_precedes_at(left@, right@, index as int));
        } else {
            assert(config_token_precedes_at(right@, left@, index as int));
        }
    }
    left.len().cmp(&right.len())
}

// Rule — Return one occurrence of each token, in ascending UTF-8 byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(sorted =>
    ensures sorted_unique_config_tokens_rule(input@, sorted@),
))]
pub fn sorted_unique_config_tokens<'a>(input: &[&'a str]) -> Vec<&'a str> {
    let mut sorted: Vec<&str> = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= input.len(), tokens_strictly_ascending(sorted@),
            token_values(sorted@) == token_values(input@.take(index as int)),
        decreases input.len() - index,
    ))]
    while index < input.len() {
        let candidate = input[index];
        let mut position = 0;
        let mut already_present = false;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                position <= sorted.len(),
                forall|i: int| 0 <= i < position ==>
                    config_token_less((#[trigger] sorted@[i]).spec_bytes(), candidate.spec_bytes()),
            invariant_except_break !already_present,
            ensures
                already_present ==> position < sorted.len(),
                position < sorted.len() ==> if already_present {
                    sorted@[position as int].spec_bytes() == candidate.spec_bytes()
                } else {
                    config_token_less(candidate.spec_bytes(), sorted@[position as int].spec_bytes())
                },
            decreases sorted.len() - position,
        ))]
        while position < sorted.len() {
            match compare_config_tokens(candidate.as_bytes(), sorted[position].as_bytes()) {
                Ordering::Less => break,
                Ordering::Equal => {
                    already_present = true;
                    break;
                }
                Ordering::Greater => position += 1,
            }
        }
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost previous = sorted@; }
        if !already_present {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert forall|i: int| position <= i < previous.len() implies
                    config_token_less(candidate.spec_bytes(), (#[trigger] previous[i]).spec_bytes()) by {
                    if i > position {
                        lemma_token_order_transitive(candidate.spec_bytes(),
                            previous[position as int].spec_bytes(), previous[i].spec_bytes());
                    }
                };
            }
            sorted.insert(position, candidate);
            #[cfg(verus_keep_ghost)]
            proof! {
                lemma_token_insertion(previous, position as int, candidate, sorted@);
            }
        } else {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(position < sorted.len());
                lemma_token_in_set(previous, position as int, candidate);
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            let prefix = input@.take(index as int);
            assert(input@.take(index + 1) =~= prefix.push(candidate));
            lemma_token_push(prefix, candidate);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(input@.take(index as int) =~= input@); }
    sorted
}
