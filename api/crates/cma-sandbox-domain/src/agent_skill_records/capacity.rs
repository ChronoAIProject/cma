use super::AgentSkillInstallation;
use crate::credential::service_reaches::canonical_service_names;
use crate::profiles::SkillRef;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_spec.rs");

/// Count exact catalogue identifiers across profile skills and all retained attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_skill_count_rule(
    profile@, history@, result
)))]
pub fn catalogue_skill_count(profile: &[SkillRef], history: &[AgentSkillInstallation]) -> usize {
    let mut names = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= profile.len(), projected_profile_ids(names@, profile@, index as int),
        decreases profile.len() - index,
    ))]
    while index < profile.len() {
        names.push(profile[index].id.as_str());
        index += 1;
    }
    index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original_profile = names@; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= history.len(),
            projected_profile_ids(original_profile, profile@, profile.len() as int),
            names@.take(profile.len() as int) == original_profile,
            projected_catalogue_ids(names@, profile@, history@, index as int),
        decreases history.len() - index,
    ))]
    while index < history.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = names@; }
        names.push(history[index].reference.id.as_str());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(names@.take(profile.len() as int) =~= previous.take(profile.len() as int));
            assert forall|i: int| 0 <= i <= index implies
                (#[trigger] names@[profile.len() + i])@ == history@[i].reference.id.0@ by {
                if i < index {
                    assert(names@[profile.len() + i] == previous[profile.len() + i]);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost supplied = names@; }
    let distinct = canonical_service_names(names);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use crate::credential::service_reaches::{before, has_value};
        use vstd::utf8::encode_utf8;
        assert(projected_catalogue_ids(supplied, profile@, history@, history.len() as int));
        let observed = distinct@.map_values(|name: &str| encode_utf8(name@));
        let expected = catalogue_skill_keys(profile@, history@);
        assert forall|i: int, j: int| 0 <= i < j < observed.len()
            implies #[trigger] observed[i] != #[trigger] observed[j] by {
            assert(before(encode_utf8(distinct@[i]@), encode_utf8(distinct@[j]@)));
            if observed[i] == observed[j] {
                let k = choose|k: int| #[trigger] crate::credential::service_reaches::first_smaller(observed[i], observed[j], k);
                assert(!(observed[i][k] < observed[j][k]));
            }
        }
        assert forall |i: int, j: int| 0 <= i < observed.len() && 0 <= j < observed.len() && i != j
            implies #[trigger] observed[i] != #[trigger] observed[j] by {
            if i > j {
                assert(observed[j] != observed[i]);
            }
        }
        assert(observed.no_duplicates());
        observed.to_set_ensures();
        observed.unique_seq_to_set();
        assert(observed.to_set().len() == observed.len());
        assert(observed.len() == distinct.len());
        let profile_keys = profile@.map_values(|skill: SkillRef| encode_utf8(skill.id.0@));
        let history_keys = history@.map_values(|item: AgentSkillInstallation| encode_utf8(item.reference.id.0@));
        let input = profile_keys + history_keys;
        input.to_set_ensures();
        assert(input.to_set() == expected);
        assert forall|i: int| 0 <= i < input.len()
            implies #[trigger] input[i] == encode_utf8(supplied[i]@) by {
            if i < profile.len() {
                assert(supplied.take(profile.len() as int)[i]@ == profile@[i].id.0@);
            } else {
                let history_index = i - profile@.len();
                assert(0 <= history_index < history@.len());
                assert(supplied[profile@.len() + history_index]@ == history@[history_index].reference.id.0@);
            }
        }
        assert forall|key: Seq<u8>| #[trigger] observed.to_set().contains(key) <==> expected.contains(key) by {
            if observed.to_set().contains(key) {
                let i = observed.lemma_contains_to_index(key);
                assert(has_value(distinct@, key));
                assert(has_value(supplied, key));
                let j = choose|j: int| 0 <= j < supplied.len() && #[trigger] encode_utf8(supplied[j]@) == key;
                assert(input[j] == key);
                input.lemma_index_contains(j);
            }
            if expected.contains(key) {
                let i = input.lemma_contains_to_index(key);
                assert(encode_utf8(supplied[i]@) == key);
                assert(has_value(supplied, key));
                assert(has_value(distinct@, key));
                let j = choose|j: int| 0 <= j < distinct@.len() && #[trigger] encode_utf8(distinct@[j]@) == key;
                assert(observed[j] == key);
                observed.lemma_index_contains(j);
            }
        }
        assert(observed.to_set() =~= expected);
    }
    distinct.len()
}
