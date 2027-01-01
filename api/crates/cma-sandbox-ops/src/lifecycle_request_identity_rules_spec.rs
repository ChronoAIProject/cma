verus! {

pub open spec fn lifecycle_skill_entry_valid(entry: LifecycleSkillRequest<'_>) -> bool {
    crate::lifecycle_service_selection_rules::lifecycle_text_id_rule(entry.id, false, true)
}

pub open spec fn lifecycle_skill_roster_rule(
    skills: &[LifecycleSkillRequest<'_>], result: Option<&[LifecycleSkillRequest<'_>]>,
) -> bool {
    let valid = forall|j: int| 0 <= j < skills@.len()
        ==> lifecycle_skill_entry_valid(#[trigger] skills@[j]);
    match result {
        Some(selected) => valid && selected@ == skills@,
        None => !valid,
    }
}

pub open spec fn lifecycle_image_request_id_rule(image: Option<&str>, result: bool) -> bool {
    match image {
        Some(id) => crate::lifecycle_service_selection_rules::lifecycle_text_id_rule(id, false, result),
        None => result,
    }
}

pub open spec fn lifecycle_connection_request_id_rule(connection: Option<&[u8]>, result: bool) -> bool {
    match connection {
        Some(id) => crate::lifecycle_validation_rules::lifecycle_identifier_rule(id, 128, result),
        None => result,
    }
}

}
