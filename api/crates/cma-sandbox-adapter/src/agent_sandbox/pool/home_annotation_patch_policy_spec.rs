verus! {

pub open spec fn home_annotation_metadata_matches_rule(
    owner: Option<&str>, sandbox: Option<&str>, generation: Option<&str>,
    deployment: &str, expected_sandbox: &str, expected_generation: &str,
    result: bool,
) -> bool {
    result <==> match (owner, sandbox, generation) {
        (Some(owner), Some(sandbox), Some(generation)) =>
            owner@ == deployment@ && sandbox@ == expected_sandbox@ && generation@ == expected_generation@,
        _ => false,
    }
}

pub open spec fn home_annotation_mismatched_value(value: Option<&str>, expected: &str) -> bool {
    match value { Some(value) => value@ != expected@, None => false }
}

pub open spec fn home_annotation_metadata_conflicts_rule(
    owner: Option<&str>, sandbox: Option<&str>, generation: Option<&str>,
    deployment: &str, expected_sandbox: &str, expected_generation: &str,
    result: bool,
) -> bool {
    result <==> home_annotation_mismatched_value(owner, deployment)
        || home_annotation_mismatched_value(sandbox, expected_sandbox)
        || home_annotation_mismatched_value(generation, expected_generation)
}

pub open spec fn home_annotation_object_matches_rule(
    name: &str, uid: Option<&str>, expected_name: &str, expected_uid: &str, result: bool,
) -> bool {
    result <==> name@ == expected_name@ && match uid {
        Some(uid) => uid@ == expected_uid@,
        None => false,
    }
}

pub open spec fn home_annotation_retry_conflict_rule(
    code: u16, reason: &str, remaining: u8, result: bool,
) -> bool {
    result <==> code == 409 && reason@ == "Conflict"@ && remaining > 0
}

pub open spec fn home_annotation_retains_original_identity_rule(
    origin: HomeAnnotationOriginIdentity<'_>, expected: HomeAnnotationOriginIdentity<'_>,
    result: bool,
) -> bool {
    let name_matches = match (origin.sandbox_name, expected.sandbox_name) {
        (Some(origin), Some(expected)) => origin@ == expected@,
        (None, None) => true,
        _ => false,
    };
    result <==> origin.claim_uid@ == expected.claim_uid@
        && origin.claim_name@ == expected.claim_name@
        && name_matches && origin.sandbox_uid@ == expected.sandbox_uid@
        && origin.pvc_uid@ == expected.pvc_uid@
}

pub open spec fn home_annotation_has_claim_version_rule(version: &str, result: bool) -> bool {
    result <==> version@.len() > 0
}

pub open spec fn home_annotation_action_rule(
    published: Option<&str>, expected: &str, sandbox: bool, identity_present: bool,
    result: HomeAnnotationAction<'_>,
) -> bool {
    let different = match published { Some(text) => text@ != expected@, None => false };
    let reusable = match published {
        Some(text) => text@ == expected@ && (!sandbox || identity_present),
        None => false,
    };
    match result {
        HomeAnnotationAction::Reuse => reusable,
        HomeAnnotationAction::ValidateThenReuse(text) => different && !sandbox && published == Some(text),
        HomeAnnotationAction::ValidateThenPatch(text) => different && sandbox && published == Some(text),
        HomeAnnotationAction::Patch => !different && !reusable,
    }
}

pub open spec fn home_annotation_visible_rule(
    published: Option<&str>, expected: &str, sandbox: bool, identity_present: bool, result: bool,
) -> bool {
    result <==> match published {
        Some(text) => text@ == expected@ && (!sandbox || identity_present),
        None => false,
    }
}

}
