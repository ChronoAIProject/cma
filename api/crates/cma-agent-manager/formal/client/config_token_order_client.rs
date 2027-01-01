use cma_agent_manager::{compare_config_tokens, config_token_precedes_at, sorted_unique_config_tokens};
use std::cmp::Ordering;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn first_difference_or_prefix(left: Seq<u8>, right: Seq<u8>) -> bool {
    (left.len() < right.len() && left == right.take(left.len() as int))
    || exists|i: int| 0 <= i < left.len() && i < right.len() && #[trigger] left[i] < right[i]
        && left.take(i) == right.take(i)
}

proof fn explain_first_difference(left: Seq<u8>, right: Seq<u8>, cut: int)
    requires config_token_precedes_at(left, right, cut),
    ensures first_difference_or_prefix(left, right),
{
    assert(left.take(cut) =~= right.take(cut));
    if cut == left.len() {
        assert(left.take(cut) =~= left);
    } else {
        assert(left[cut] < right[cut]);
    }
}

pub fn check_lexical_order(left: &[u8], right: &[u8]) {
    let order = compare_config_tokens(left, right);
    proof {
        match order {
            Ordering::Less => {
                let witness = choose|cut: int| #[trigger] config_token_precedes_at(left@, right@, cut);
                if config_token_precedes_at(left@, right@, witness) {
                    explain_first_difference(left@, right@, witness);
                }
            },
            Ordering::Greater => {
                let witness = choose|cut: int| #[trigger] config_token_precedes_at(right@, left@, cut);
                if config_token_precedes_at(right@, left@, witness) {
                    explain_first_difference(right@, left@, witness);
                }
            },
            Ordering::Equal => {},
        }
    }
    let ghost expected = match order {
        Ordering::Less => first_difference_or_prefix(left@, right@),
        Ordering::Equal => left@ == right@,
        Ordering::Greater => first_difference_or_prefix(right@, left@),
    };
    assert(expected); // checks config_token_order_rule as config_token_order_rule with config_token_order_client::check_lexical_order in access_boundary::retained_access_boundaries
}

pub fn check_lexical_examples() {
    let prefix = compare_config_tokens(&[b'a'], &[b'a', b'B']);
    let case_order = compare_config_tokens(&[b'a'], &[b'B']);
    let equal = compare_config_tokens(&[b'a'], &[b'a']);
    assert(prefix == Ordering::Less && case_order == Ordering::Greater && equal == Ordering::Equal);
}

pub open spec fn token_bytes(tokens: Seq<&str>) -> Seq<Seq<u8>> {
    tokens.map_values(|token: &str| token.spec_bytes())
}

pub fn check_sorted_unique(input: &[&str]) {
    let sorted = sorted_unique_config_tokens(input);
    let ghost original = token_bytes(input@);
    let ghost returned = token_bytes(sorted@);
    assert(original.to_set() == returned.to_set()); // checks sorted_unique_config_tokens_rule as sorted_unique_config_tokens_rule with config_token_order_client::check_sorted_unique in access_boundary::retained_access_boundaries
    assert forall|i: int, j: int| #![trigger returned[i], returned[j]]
        0 <= i < j < returned.len() implies first_difference_or_prefix(returned[i], returned[j]) by {
        assert(returned[i] == sorted@[i].spec_bytes());
        assert(returned[j] == sorted@[j].spec_bytes());
        let witness = choose|cut: int| #[trigger] config_token_precedes_at(returned[i], returned[j], cut);
        explain_first_difference(returned[i], returned[j], witness);
    };
}

pub fn check_sorted_unique_empty() {
    let input: &[&str] = &[];
    let sorted = sorted_unique_config_tokens(input);
    proof {
        assert(input@ =~= Seq::<&str>::empty());
        assert(token_bytes(input@) =~= Seq::<Seq<u8>>::empty());
        let ghost original = token_bytes(input@);
        token_bytes(sorted@).to_set_ensures();
        original.to_set_ensures();
        if sorted@.len() > 0 {
            let first = token_bytes(sorted@)[0];
            assert(token_bytes(sorted@).len() == sorted@.len());
            assert(token_bytes(sorted@).contains(first));
            assert(original.to_set().contains(first));
            assert(original.contains(first));
        }
    }
    assert(sorted.len() == 0);
}
}
