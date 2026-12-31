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
                ::vstd::prelude::proof! { assert(config_token_precedes_at(left@, right@, index as int)); }
                return Ordering::Less;
            }
            Ordering::Greater => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(config_token_precedes_at(right@, left@, index as int)); }
                return Ordering::Greater;
            }
            Ordering::Equal => {}
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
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
        ::vstd::prelude::proof_decl! { let ghost previous = sorted@; }
        if !already_present {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lemma_token_order_transitive(first: Seq<u8>, middle: Seq<u8>, last: Seq<u8>)
                    requires config_token_less(first, middle), config_token_less(middle, last),
                    ensures config_token_less(first, last),
                {
                    let left = choose|cut: int| #[trigger] config_token_precedes_at(first, middle, cut);
                    let right = choose|cut: int| #[trigger] config_token_precedes_at(middle, last, cut);
                    let cut = if left < right { left } else { right };
                    assert forall|i: int| 0 <= i < cut implies #[trigger] first[i] == last[i] by {
                        assert(first[i] == middle[i] && middle[i] == last[i]);
                    };
                    if left < right {
                        assert(middle[cut] == last[cut]);
                    } else if right < left {
                        assert(first[cut] == middle[cut]);
                    }
                    assert(config_token_precedes_at(first, last, cut));
                }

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
            ::vstd::prelude::proof! {
                proof fn lemma_token_insertion(before: Seq<&str>, pos: int, token: &str, after: Seq<&str>)
                    requires
                        0 <= pos <= before.len(), tokens_strictly_ascending(before),
                        after == before.insert(pos, token),
                        forall|i: int| 0 <= i < pos ==>
                            config_token_less((#[trigger] before[i]).spec_bytes(), token.spec_bytes()),
                        forall|i: int| pos <= i < before.len() ==>
                            config_token_less(token.spec_bytes(), (#[trigger] before[i]).spec_bytes()),
                    ensures
                        tokens_strictly_ascending(after),
                        token_values(after) == token_values(before).insert(token.spec_bytes()),
                {
                    before.insert_ensures(pos, token);
                    assert forall|i: int, j: int| #![trigger after[i], after[j]]
                        0 <= i < j < after.len() implies
                        config_token_less(after[i].spec_bytes(), after[j].spec_bytes()) by {
                        let old_i = if i < pos { i } else { i - 1 };
                        let old_j = if j < pos { j } else { j - 1 };
                        if i == pos {
                            assert(after[j] == before[old_j]);
                        } else if j == pos {
                            assert(after[i] == before[old_i]);
                        } else {
                            assert(after[i] == before[old_i] && after[j] == before[old_j]);
                        }
                    };
                    let source = before.map_values(|text: &str| text.spec_bytes());
                    let result = after.map_values(|text: &str| text.spec_bytes());
                    assert(result =~= source.insert(pos, token.spec_bytes())) by {
                        source.insert_ensures(pos, token.spec_bytes());
                        assert forall|i: int| 0 <= i < result.len()
                            implies result[i] == source.insert(pos, token.spec_bytes())[i] by {
                            if i < pos {
                                assert(after[i] == before[i]);
                            } else if i > pos {
                                assert(after[i] == before[i - 1]);
                            }
                        };
                    };
                    vstd::seq_lib::to_multiset_insert(source, pos, token.spec_bytes());
                    result.to_set_ensures();
                    source.to_set_ensures();
                    assert(result.to_set() =~= source.to_set().insert(token.spec_bytes())) by {
                        assert forall|key: Seq<u8>| #[trigger] result.to_set().contains(key) <==>
                            source.to_set().insert(token.spec_bytes()).contains(key) by {
                            vstd::seq_lib::to_multiset_contains(result, key);
                            vstd::seq_lib::to_multiset_contains(source, key);
                            broadcast use vstd::multiset::group_multiset_axioms;
                        };
                    };
                }

                lemma_token_insertion(previous, position as int, candidate, sorted@);
            }
        } else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lemma_token_in_set(tokens: Seq<&str>, pos: int, token: &str)
                    requires 0 <= pos < tokens.len(), token.spec_bytes() == tokens[pos].spec_bytes(),
                    ensures token_values(tokens).contains(token.spec_bytes()),
                {
                    let bytes = tokens.map_values(|text: &str| text.spec_bytes());
                    assert(bytes[pos] == token.spec_bytes());
                    bytes.to_set_ensures();
                }

                assert(position < sorted.len());
                lemma_token_in_set(previous, position as int, candidate);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn lemma_token_push(tokens: Seq<&str>, token: &str)
                ensures token_values(tokens.push(token)) == token_values(tokens).insert(token.spec_bytes()),
            {
                tokens.lemma_push_map_commute(|value: &str| value.spec_bytes(), token);
                tokens.map_values(|value: &str| value.spec_bytes()).lemma_push_to_set_commute(token.spec_bytes());
            }

            let prefix = input@.take(index as int);
            assert(input@.take(index + 1) =~= prefix.push(candidate));
            lemma_token_push(prefix, candidate);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(input@.take(index as int) =~= input@); }
    sorted
}
