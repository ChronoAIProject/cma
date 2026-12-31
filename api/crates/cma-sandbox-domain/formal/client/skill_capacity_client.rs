use cma_sandbox_domain::agent_skill_records::capacity::catalogue_skill_count;
use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::profiles::SkillRef;
use vstd::prelude::*;

verus! {

pub fn check_catalogue_skill_count(profile: &[SkillRef], history: &[AgentSkillInstallation])
    requires
        profile@.len() == 2,
        history@.len() == 2,
        profile@[0].id.0@ == profile@[1].id.0@,
        history@[0].reference.id.0@ == profile@[0].id.0@,
        history@[1].reference.id.0@ != profile@[0].id.0@,
{
    let actual = catalogue_skill_count(profile, history);
    proof {
        use vstd::utf8::{encode_utf8, encode_utf8_decode_utf8};
        use cma_sandbox_domain::agent_skill_records::capacity::{
            catalogue_skill_count_rule, catalogue_skill_keys,
        };
        let first = encode_utf8(profile@[0].id.0@);
        let second = encode_utf8(history@[1].reference.id.0@);
        encode_utf8_decode_utf8(profile@[0].id.0@);
        encode_utf8_decode_utf8(history@[1].reference.id.0@);
        assert(first != second);
        let profile_ids = profile@.map_values(|skill: SkillRef| encode_utf8(skill.id.0@));
        let history_ids = history@.map_values(|item: AgentSkillInstallation| encode_utf8(item.reference.id.0@));
        let input = profile_ids + history_ids;
        assert(input =~= seq![first, first, first, second]);
        input.to_set_ensures();
        assert(input[0] == first);
        assert(input[3] == second);
        input.lemma_index_contains(0);
        input.lemma_index_contains(3);
        let expected = set![first, second];
        let keys = catalogue_skill_keys(profile@, history@);
        assert(keys == input.to_set());
        assert forall|key: Seq<u8>| #[trigger] keys.contains(key) implies expected.contains(key) by {
            let index = input.lemma_contains_to_index(key);
            assert(key == first || key == second);
        }
        assert forall|key: Seq<u8>| #[trigger] expected.contains(key) implies keys.contains(key) by {
            assert(keys.contains(first));
            assert(keys.contains(second));
        }
        assert(keys =~= expected);
        assert(keys.len() == 2);
        assert(catalogue_skill_count_rule(profile@, history@, actual));
        assert(actual == 2); // checks catalogue_skill_count_rule with skill_capacity_client::check_catalogue_skill_count in skill_material::catalogue_capacity_counts_distinct_ids_across_all_attempts
    }
}

}
