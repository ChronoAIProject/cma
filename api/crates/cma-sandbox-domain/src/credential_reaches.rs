//! Exact retained credential scopes and canonical unions of service identifiers.

use cma_types::content_digest::order::{compare, sort_entries};
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_reaches_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EffectiveReachSource<'a, T> {
    Scope(&'a [T]),
    CanonicalUnion,
}

/// Rule — A present scope supplies exactly its stored services, even if empty. Only absence uses the canonical union.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    effective_reach_source_result(scope, result),
))]
pub fn effective_reach_source<T>(scope: Option<&[T]>) -> EffectiveReachSource<'_, T> {
    match scope {
        Some(services) => EffectiveReachSource::Scope(services),
        None => EffectiveReachSource::CanonicalUnion,
    }
}

/// Rule — Return every admitted service exactly once in UTF-8 lexicographic order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    canonical_reach_union_result(entries@, result@),
))]
pub fn canonical_reach_union<'a>(mut entries: Vec<(&'a str, ())>) -> Vec<&'a str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = entries@; }
    sort_entries(entries.as_mut_slice());
    let mut reaches: Vec<&str> = Vec::new();
    let mut index: usize = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries.len(),
            ordered_permutation(original, entries@),
            increasing_text(reaches@),
            matching_members(entries@.take(index as int), reaches@),
            index == 0 ==> reaches@.len() == 0,
            index > 0 ==> reaches@.len() > 0
                && reaches@.last().spec_bytes() == entries@[index as int - 1].0.spec_bytes(),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let text = entries[index].0;
        let order = if index == 0 {
            Ordering::Less
        } else {
            compare(entries[index - 1].0.as_bytes(), text.as_bytes())
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior = reaches@; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let i = index as int;
            assert(text == entries@[i].0);
            if i > 0 {
                assert(cmp_rule(entries@[i - 1].0.spec_bytes(), text.spec_bytes(), order));
                assert(key_order(entries@[i - 1], entries@[i]));
                let predecessor = entries@[i - 1].0.spec_bytes();
                exclusive_order(text.spec_bytes(), predecessor);
                if order is Greater {
                    assert(false);
                }
                assert(prior.last().spec_bytes() == predecessor);
            }
        }
        let distinct = matches!(order, Ordering::Less | Ordering::Greater);
        if distinct {
            reaches.push(text);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let i = index as int;
            let before = entries@.take(i);
            let after = entries@.take(i + 1);
            assert(after =~= before.push(entries@[i]));
            if distinct {
                assert(reaches@ =~= prior.push(text));
                assert(reaches@.len() == prior.len() + 1);
                assert(reaches@.last() == text);
                assert forall |j: int, k: int| 0 <= j < k < reaches@.len()
                    implies lex_less((#[trigger] reaches@[j]).spec_bytes(), (#[trigger] reaches@[k]).spec_bytes()) by {
                    assert(reaches@[j] == prior[j]);
                    if k < prior.len() {
                        assert(reaches@[k] == prior[k]);
                        assert(lex_less(prior[j].spec_bytes(), prior[k].spec_bytes()));
                    } else {
                        assert(k == prior.len() && i > 0);
                        assert(reaches@[k] == text);
                        assert(order is Less);
                        assert(lex_less(prior.last().spec_bytes(), text.spec_bytes()));
                        if j < prior.len() - 1 {
                            assert(prior.last() == prior[prior.len() - 1]);
                            assert(lex_less(prior[j].spec_bytes(), prior.last().spec_bytes()));
                            transitive_order(prior[j].spec_bytes(), prior.last().spec_bytes(), text.spec_bytes());
                        } else {
                            assert(j == prior.len() - 1 && prior[j] == prior.last());
                        }
                    }
                }
            } else {
                assert(i > 0 && reaches@ == prior);
                assert(before[i - 1] == entries@[i - 1]);
                assert(before[i - 1].0.spec_bytes() == text.spec_bytes());
                assert(entry_member(before, text.spec_bytes()));
            }
            assert forall |key: Seq<u8>| text_member(reaches@, key) == entry_member(after, key) by {
                entry_append(before, entries@[i], key);
                assert(text_member(prior, key) == entry_member(before, key));
                if distinct {
                    reach_append(prior, text, key);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(entries@.take(index as int) =~= entries@);
        same_entry_members(original, entries@);
        assert forall |key: Seq<u8>| text_member(reaches@, key) == entry_member(original, key) by {
            assert(entry_member(original, key) == entry_member(entries@, key));
            assert(text_member(reaches@, key) == entry_member(entries@, key));
        }
    }
    reaches
}
