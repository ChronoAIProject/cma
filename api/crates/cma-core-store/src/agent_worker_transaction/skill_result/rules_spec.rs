verus! {

pub open spec fn skill_result_guard_rule<G>(
    required: bool, guard: Option<G>, result: Result<Option<G>, SkillResultRefusal>,
) -> bool {
    match result {
        Ok(kept) => kept == guard && required == (guard is Some),
        Err(refusal) => refusal is GuardMismatch && required != (guard is Some),
    }
}

pub open spec fn skill_parent_stored_rule<T>(row: Option<T>, result: Result<T, SkillResultRefusal>) -> bool {
    match result {
        Ok(parent) => row == Some(parent),
        Err(refusal) => refusal is ParentMissing && row is None,
    }
}

}
