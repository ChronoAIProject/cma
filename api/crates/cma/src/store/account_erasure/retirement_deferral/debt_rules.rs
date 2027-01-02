//! Check supplemental credential debt identity and track its exact settlement keys.

use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("debt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SupplementalDebt<'a> {
    pub field_count: usize,
    pub generation: i64,
    pub captured_generation: Option<i64>,
    pub shard: i64,
    pub fence: i64,
    pub resource_kind: Option<&'a str>,
    pub resource_id: Option<&'a str>,
    pub debt_kind: Option<&'a str>,
    pub null_source: bool,
    pub exact_payload: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures erasure_supplement_identity_rule(debt, sandbox, expected_shard, accepted),
))]
pub fn supplemental_identity_matches(
    debt: &SupplementalDebt<'_>,
    sandbox: &str,
    expected_shard: i64,
) -> bool {
    debt.field_count == 3
        && debt.generation > 0
        && debt.captured_generation == Some(debt.generation)
        && debt.shard == expected_shard
        && debt.fence > 0
        && matches!(debt.resource_kind, Some(kind) if kind == "sandbox")
        && matches!(debt.resource_id, Some(id) if id == sandbox)
        && matches!(debt.debt_kind, Some(kind) if kind == "credential_revoke")
        && debt.null_source
        && debt.exact_payload
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures erasure_supplement_key_rule(id, debt_key, expected, accepted),
))]
pub fn supplemental_key_matches(id: Option<&str>, debt_key: Option<&str>, expected: &str) -> bool {
    matches!((id, debt_key), (Some(id), Some(key)) if id == expected && key == expected)
}

/// Admit an exact set of distinct retained keys.
#[cfg_attr(verus_keep_ghost, verus_spec(outstanding =>
    ensures erasure_supplement_outstanding_rule(keys@, outstanding),
))]
pub fn supplement_outstanding(keys: &[&str]) -> Option<HashSet<String>> {
    let mut outstanding = HashSet::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        broadcast use vstd::laws_eq::group_laws_eq;
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
        assert(outstanding.deep_view() =~= Set::<Seq<char>>::empty());
        assert forall |text: Seq<char>| #[trigger] outstanding.deep_view().contains(text)
            == listed_supplement(keys@, 0, text) by {}
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            vstd::std_specs::hash::hash_set_inv(&outstanding),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            distinct_supplements(keys@, index as int),
            forall |text: Seq<char>| #[trigger] outstanding.deep_view().contains(text)
                == listed_supplement(keys@, index as int, text),
        decreases keys.len() - index
    ))]
    while index < keys.len() {
        let key = keys[index].to_owned();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost before = outstanding;
            let ghost incoming = key;
        }
        let inserted = outstanding.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, &outstanding, incoming, inserted,
            );
        }
        if !inserted {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = choose |i: int| 0 <= i < index && keys@[i]@ == incoming@;
                assert(keys@[i]@ == keys@[index as int]@);
            }
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: int, j: int| 0 <= i < j < index + 1 implies
                #[trigger] keys@[i]@ != #[trigger] keys@[j]@ by {
                if j == index {
                    assert(!before.deep_view().contains(incoming@));
                    assert(listed_supplement(keys@, index as int, keys@[i]@));
                }
            }
            assert forall |text: Seq<char>|
                #[trigger] outstanding.deep_view().contains(text)
                    == listed_supplement(keys@, index + 1, text) by {
                    if listed_supplement(keys@, index + 1, text) {
                        let i = choose |i: int| 0 <= i < index + 1 && keys@[i]@ == text;
                        if i < index {
                            assert(listed_supplement(keys@, index as int, text));
                        }
                    } else if before.deep_view().contains(text) {
                        let i = choose |i: int| 0 <= i < index && keys@[i]@ == text;
                        assert(i < index + 1);
                    }
                }
        }
        index += 1;
    }
    Some(outstanding)
}

/// A settled receipt removes only its exact outstanding key.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires vstd::std_specs::hash::hash_set_inv(old(outstanding)),
    ensures erasure_supplement_receipt_rule(
        old(outstanding).deep_view(), key@, settled, final(outstanding).deep_view(), accepted,
    ), vstd::std_specs::hash::hash_set_inv(final(outstanding)),
))]
pub fn settle_supplement(outstanding: &mut HashSet<String>, key: &String, settled: bool) -> bool {
    if !settled {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost before = *outstanding;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        broadcast use vstd::laws_eq::group_laws_eq;
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
    }
    let removed = outstanding.remove(key);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::std_specs::hash::lemma_hash_set_remove_ensures_if_obeys_deep_eq(
            &before, &*outstanding, key, removed,
        );
    }
    removed
}

/// Authorize retirement only after all admitted supplemental keys were removed.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    requires vstd::std_specs::hash::hash_set_inv(outstanding),
    ensures erasure_supplements_complete_rule(outstanding.deep_view(), complete),
))]
pub fn supplements_complete(outstanding: &HashSet<String>) -> bool {
    let complete = outstanding.is_empty();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let raw = outstanding@;
        let text = outstanding.deep_view();
        if complete {
            assert forall |key: Seq<char>| !#[trigger] text.contains(key) by {
                if text.contains(key) {
                    let value = choose |value: String| raw.contains(value) && #[trigger] value@ == key;
                    assert(raw.contains(value));
                }
            }
            assert(text =~= Set::<Seq<char>>::empty());
        } else {
            let value = choose |value: String| raw.contains(value);
            assert(text.contains(value@));
        }
    }
    complete
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SupplementalWrite {
    Insert,
    Reuse,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures erasure_supplemental_write_rule(prior, write),
))]
pub fn supplemental_write(prior: Option<&[bool]>) -> SupplementalWrite {
    let Some(fields) = prior else {
        return SupplementalWrite::Insert;
    };
    if fields.len() != 14 {
        return SupplementalWrite::Refuse;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(), fields.len() == 14, prior == Some(fields),
            forall |i: int| 0 <= i < index ==> #[trigger] fields@[i],
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        if !fields[index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(exists |i: int| 0 <= i < 14 && !#[trigger] fields@[i]) by {
                    assert(!fields@[index as int]);
                }
            }
            return SupplementalWrite::Refuse;
        }
        index += 1;
    }
    SupplementalWrite::Reuse
}
