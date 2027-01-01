use vstd::utf8::encode_utf8;

verus! {

pub open spec fn projected_profile_ids(names: Seq<&str>, profile: Seq<SkillRef>, end: int) -> bool {
    &&& names.len() == end
    &&& forall|i: int| 0 <= i < end ==> (#[trigger] names[i])@ == profile[i].id.0@
}

pub open spec fn projected_catalogue_ids(
    names: Seq<&str>, profile: Seq<SkillRef>, history: Seq<AgentSkillInstallation>, end: int,
) -> bool {
    &&& names.len() == profile.len() + end
    &&& projected_profile_ids(names.take(profile.len() as int), profile, profile.len() as int)
    &&& forall|i: int| 0 <= i < end ==> (#[trigger] names[profile.len() + i])@ == history[i].reference.id.0@
}

pub open spec fn catalogue_skill_keys(
    profile: Seq<SkillRef>, history: Seq<AgentSkillInstallation>,
) -> Set<Seq<u8>> {
    let profile_keys = profile.map_values(|skill: SkillRef| encode_utf8(skill.id.0@));
    let history_keys = history.map_values(|item: AgentSkillInstallation| encode_utf8(item.reference.id.0@));
    (profile_keys + history_keys).to_set()
}

pub open spec fn catalogue_skill_count_rule(
    profile: Seq<SkillRef>, history: Seq<AgentSkillInstallation>, result: usize,
) -> bool {
    result == catalogue_skill_keys(profile, history).len()
}

}
