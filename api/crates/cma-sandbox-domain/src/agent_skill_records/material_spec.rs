verus! {

pub open spec fn installed_skill_matches(row: AgentSkillInstallation, id: Seq<char>) -> bool {
    row.reference.id.0@ == id && row.status is Installed
}

pub open spec fn latest_installed_skill_rule(
    rows: Seq<AgentSkillInstallation>, id: Seq<char>, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => 0 <= index < rows.len() && installed_skill_matches(rows[index as int], id)
            && forall|i: int| index < i < rows.len() ==> !installed_skill_matches(#[trigger] rows[i], id),
        None => forall|i: int| 0 <= i < rows.len() ==> !installed_skill_matches(#[trigger] rows[i], id),
    }
}

pub open spec fn first_prepared_skill_rule(
    prepared: Option<&[ResolvedAgentSkill]>, id: Seq<char>, result: Option<&ResolvedAgentSkill>,
) -> bool {
    match (prepared, result) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(rows), None) => forall|i: int| 0 <= i < rows@.len() ==> (#[trigger] rows@[i]).id.0@ != id,
        (Some(rows), Some(skill)) => exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i] == *skill
            && skill.id.0@ == id
            && (forall|j: int| 0 <= j < i ==> (#[trigger] rows@[j]).id.0@ != id),
    }
}

pub open spec fn effective_skill_material_rule(
    rows: Seq<AgentSkillInstallation>, prepared: Option<&[ResolvedAgentSkill]>, id: Seq<char>,
    result: Option<&ResolvedAgentSkill>,
) -> bool {
    exists|index: Option<usize>| #[trigger] latest_installed_skill_rule(rows, id, index)
        && match index {
            Some(i) => match rows[i as int].material {
                Some(skill) => result is Some && *result->Some_0 == skill,
                None => first_prepared_skill_rule(prepared, id, result),
            },
            None => first_prepared_skill_rule(prepared, id, result),
        }
}

}
