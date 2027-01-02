use cma_sandbox_domain::credential_reaches::{
    canonical_reach_union, effective_reach_source, EffectiveReachSource,
};

#[test]
fn present_scope_keeps_order_duplicates_and_empty() {
    let retained = ["z", "", "z", "a"];
    match effective_reach_source(Some(&retained)) {
        EffectiveReachSource::Scope(values) => assert_eq!(values, retained),
        EffectiveReachSource::CanonicalUnion => panic!("present scope was replaced"),
    }
    assert!(matches!(
        effective_reach_source(Some(&[] as &[&str])),
        EffectiveReachSource::Scope([])
    ));
    assert!(matches!(
        effective_reach_source(None::<&[&str]>),
        EffectiveReachSource::CanonicalUnion
    ));
}

#[test]
fn canonical_union_keeps_every_distinct_identifier_in_byte_order() {
    let candidates = ["z", "é", "ab", "", "z", "a", "é", "日本", "A"];
    let actual = canonical_reach_union(candidates.into_iter().map(|id| (id, ())).collect());
    assert_eq!(actual, ["", "A", "a", "ab", "z", "é", "日本"]);
    assert!(canonical_reach_union(Vec::new()).is_empty());
}
