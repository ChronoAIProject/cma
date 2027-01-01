//! Decide whether the optional provisioning and owner admission settings apply.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_admission_decision_spec.rs");

use crate::process_config_decision::{
    admission_cohort_count_valid, process_token_valid, TokenKind, MAX_ADMISSION_COHORT,
};
use crate::scalar_config_decision::{unsigned_decimal, unsigned_in_range};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotFatherPlan {
    Disabled,
    Configure { binding: String, username: String },
    Invalid,
}

// Rule — Split exactly at commas, preserving empty fields, and refuse sixteen or more separators.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admission_cohort_split_rule(value, result),
))]
pub fn split_admission_cohort(value: &str) -> Option<Vec<&str>> {
    let mut entries = Vec::new();
    let mut remaining = value;
    let mut bytes = remaining.as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(), bytes@ == remaining.spec_bytes(), entries.len() < MAX_ADMISSION_COHORT,
            comma_terminated(entries@) + remaining.spec_bytes() =~= value.spec_bytes(),
            entries.len() + comma_count(remaining.spec_bytes()) == comma_count(value.spec_bytes()),
            !(remaining.spec_bytes().take(index as int)).contains(44u8),
            forall|i: int| 0 <= i < entries@.len() ==>
                !(#[trigger] entries@[i]).spec_bytes().contains(44u8),
        ensures index == bytes.len(),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == b',' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lemma_admission_comma_boundary(value: &str, cut: int)
                    requires 0 <= cut < value.spec_bytes().len(), value.spec_bytes()[cut] == 44,
                    ensures utf8::is_char_boundary(value.spec_bytes(), cut),
                {
                    utf8::encode_utf8_valid_utf8(value@);
                    utf8::is_char_boundary_iff_not_is_continuation_byte(value.spec_bytes(), cut);
                }

                lemma_admission_comma_boundary(remaining, index as int);
            }
            let (entry, tail) = remaining.split_at(index);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lemma_comma_followed_by_boundary(value: &str)
                    requires 0 < value.spec_bytes().len(), value.spec_bytes()[0] == 44,
                    ensures utf8::is_char_boundary(value.spec_bytes(), 1),
                {
                    let bytes = value.spec_bytes();
                    utf8::encode_utf8_valid_utf8(value@);
                    assert(utf8::length_of_first_scalar(bytes) == 1);
                    reveal_with_fuel(utf8::is_char_boundary, 2);
                }

                assert(tail.spec_bytes()[0] == 44u8);
                lemma_comma_followed_by_boundary(tail);
            }
            let (_, rest) = tail.split_at(1);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lemma_comma_count_concat(left: Seq<u8>, right: Seq<u8>)
                    ensures comma_count(left + right) == comma_count(left) + comma_count(right),
                    decreases left.len(),
                {
                    reveal_with_fuel(comma_count, 2);
                    if left.len() != 0 {
                        lemma_comma_count_concat(left.drop_first(), right);
                        assert((left + right).drop_first() =~= left.drop_first() + right);
                        assert((left + right)[0] == left[0]);
                    } else {
                        assert(left + right =~= right);
                    }
                }

                proof fn lemma_no_comma_count(bytes: Seq<u8>)
                    requires !bytes.contains(44),
                    ensures comma_count(bytes) == 0,
                    decreases bytes.len(),
                {
                    if bytes.len() > 0 {
                        assert(bytes[0] != 44);
                        assert(!bytes.drop_first().contains(44)) by {
                            if bytes.drop_first().contains(44) {
                                let i = choose|i: int| 0 <= i < bytes.drop_first().len()
                                    && #[trigger] bytes.drop_first()[i] == 44;
                                assert(bytes[i + 1] == 44);
                            }
                        };
                        lemma_no_comma_count(bytes.drop_first());
                    }
                }

                broadcast use vstd::seq_lib::group_to_multiset_ensures;
                broadcast use vstd::multiset::group_multiset_axioms;
                assert(tail.spec_bytes() =~= seq![44u8] + rest.spec_bytes());
                assert(remaining.spec_bytes() =~= entry.spec_bytes() + tail.spec_bytes());
                lemma_comma_count_concat(entry.spec_bytes(), tail.spec_bytes());
                lemma_comma_count_concat(seq![44u8], rest.spec_bytes());
                assert(comma_count(seq![44u8]) == 1) by (compute);
                assert(entry.spec_bytes() =~= remaining.spec_bytes().take(index as int));
                lemma_no_comma_count(entry.spec_bytes());
                assert(comma_count(remaining.spec_bytes()) == 1 + comma_count(rest.spec_bytes()));
            }
            if entries.len() == MAX_ADMISSION_COHORT - 1 {
                return None;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost previous = entries@; }
            entries.push(entry);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(comma_terminated, 2);
                assert(entries@.drop_last() =~= previous);
                assert(remaining.spec_bytes() =~= entry.spec_bytes() + seq![44u8] + rest.spec_bytes());
            }
            remaining = rest;
            bytes = rest.as_bytes();
            index = 0;
        } else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let bytes = remaining.spec_bytes();
                assert(bytes.take(index + 1) =~= bytes.take(index as int).push(bytes[index as int]));
                assert(!bytes.take(index + 1).contains(44u8));
            }
            index += 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost previous = entries@; }
    entries.push(remaining);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn lemma_no_remaining_commas(bytes: Seq<u8>)
            requires !bytes.contains(44),
            ensures comma_count(bytes) == 0,
            decreases bytes.len(),
        {
            if bytes.len() > 0 {
                assert(bytes[0] != 44);
                assert(!bytes.drop_first().contains(44)) by {
                    if bytes.drop_first().contains(44) {
                        let i = choose|i: int| 0 <= i < bytes.drop_first().len()
                            && #[trigger] bytes.drop_first()[i] == 44;
                        assert(bytes[i + 1] == 44);
                    }
                };
                lemma_no_remaining_commas(bytes.drop_first());
            }
        }

        broadcast use vstd::seq_lib::group_to_multiset_ensures;
        reveal_with_fuel(comma_terminated, 2);
        assert(entries@.drop_last() =~= previous);
        assert(remaining.spec_bytes().take(index as int) =~= remaining.spec_bytes());
        lemma_no_remaining_commas(remaining.spec_bytes());
        assert(comma_terminated(entries@) =~= value.spec_bytes().push(44u8));
    }
    Some(entries)
}

// Rule — The admission cohort contains at most sixteen distinct, canonical Agent tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures admission_cohort_entries_rule(entries@, valid),
))]
pub fn admission_cohort_entries_valid(entries: &[&str]) -> bool {
    if !admission_cohort_count_valid(entries.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries.len() <= MAX_ADMISSION_COHORT,
            forall|i: int| 0 <= i < index ==> admission_agent_token((#[trigger] entries@[i])@),
            forall|i: int, j: int| #![trigger entries@[i], entries@[j]]
                0 <= i < j < index ==> entries@[i]@ != entries@[j]@,
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let entry = entries[index];
        if !process_token_valid(TokenKind::AdmissionAgent, entry.as_bytes()) {
            return false;
        }
        let mut previous = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                previous <= index < entries.len() <= MAX_ADMISSION_COHORT,
                entry@ == entries@[index as int]@,
                forall|i: int| 0 <= i < previous ==> (#[trigger] entries@[i])@ != entry@,
            decreases index - previous,
        ))]
        while previous < index {
            if entries[previous] == entry {
                return false;
            }
            previous += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int, j: int| #![trigger entries@[i], entries@[j]]
                0 <= i < j <= index implies entries@[i]@ != entries@[j]@ by {
                if j == index {
                    assert(entries@[i]@ != entry@);
                }
            };
        }
        index += 1;
    }
    true
}

// Rule — Treat empty provisioning fields as absent. Configure only an exact binding and username pair.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures bot_father_plan_rule(binding, username, plan)))]
pub fn bot_father_plan(binding: Option<String>, username: Option<String>) -> BotFatherPlan {
    let binding = match binding {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    let username = match username {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    match (binding, username) {
        (None, None) => BotFatherPlan::Disabled,
        (Some(binding), Some(username)) => {
            let binding_text: &str = &binding;
            let username_text: &str = &username;
            if process_token_valid(TokenKind::BotFatherBinding, binding_text.as_bytes())
                && process_token_valid(TokenKind::TelegramUsername, username_text.as_bytes())
            {
                BotFatherPlan::Configure { binding, username }
            } else {
                BotFatherPlan::Invalid
            }
        }
        _ => BotFatherPlan::Invalid,
    }
}

// Rule — Always validate an explicit owner limit. Use two when enabled with no configured limit.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures public_owner_limit_rule(raw, enabled, limit)))]
pub fn public_owner_limit(raw: Option<&str>, enabled: bool) -> Option<Option<u16>> {
    let value = if let Some(raw) = raw {
        let value = unsigned_decimal(raw.as_bytes(), false)?;
        if !unsigned_in_range(value, 1, u16::MAX as u64) {
            return None;
        }
        value as u16
    } else {
        2
    };
    Some(if enabled { Some(value) } else { None })
}
