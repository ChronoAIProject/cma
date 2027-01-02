use cma_sandbox_domain::credential_reaches::{
    canonical_reach_union, effective_reach_source, entry_member, increasing_text, text_member, EffectiveReachSource,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_effective_reach_source() {
    let values: [u64; 3] = [7, 3, 7];
    let empty: [u64; 0] = [];
    let present = effective_reach_source(Some(&values));
    let present_empty = effective_reach_source(Some(&empty));
    let absent = effective_reach_source(None::<&[u64]>);
    assert(
        (present matches EffectiveReachSource::Scope(scope) && scope@ == values@)
        && (present_empty matches EffectiveReachSource::Scope(scope) && scope@ == empty@)
        && absent is CanonicalUnion
    ); // checks effective_reach_source_result with credential_reaches_cases::present_scope_keeps_order_duplicates_and_empty in credential_reaches_cases::present_scope_keeps_order_duplicates_and_empty
}

pub fn check_canonical_reach_union() {
    proof {
        reveal_strlit("");
        reveal_strlit("a");
        reveal_strlit("ab");
    }
    let mut input: Vec<(&str, ())> = Vec::new();
    input.push(("ab", ()));
    input.push(("a", ()));
    input.push(("ab", ()));
    input.push(("", ()));
    proof {
        assert(input@[0].0.spec_bytes() == "ab".spec_bytes());
        assert(input@[1].0.spec_bytes() == "a".spec_bytes());
        assert(input@[3].0.spec_bytes() == "".spec_bytes());
        assert(entry_member(input@, "ab".spec_bytes()));
        assert(entry_member(input@, "a".spec_bytes()));
        assert(entry_member(input@, "".spec_bytes()));
    }
    let actual = canonical_reach_union(input);
    assert(increasing_text(actual@) && text_member(actual@, "".spec_bytes()) && text_member(actual@, "a".spec_bytes()) && text_member(actual@, "ab".spec_bytes())); // checks canonical_reach_union_result with credential_reaches_cases::canonical_union_keeps_every_distinct_identifier_in_byte_order in credential_reaches_cases::canonical_union_keeps_every_distinct_identifier_in_byte_order
}

}
