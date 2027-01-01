#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_annotation_patch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_metadata_matches_rule(owner, sandbox, generation, deployment, expected_sandbox, expected_generation, result)))]
pub fn home_annotation_metadata_matches(
    owner: Option<&str>,
    sandbox: Option<&str>,
    generation: Option<&str>,
    deployment: &str,
    expected_sandbox: &str,
    expected_generation: &str,
) -> bool {
    matches!((owner, sandbox, generation), (Some(owner), Some(sandbox), Some(generation))
        if owner == deployment && sandbox == expected_sandbox && generation == expected_generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_metadata_conflicts_rule(owner, sandbox, generation, deployment, expected_sandbox, expected_generation, result)))]
pub fn home_annotation_metadata_conflicts(
    owner: Option<&str>,
    sandbox: Option<&str>,
    generation: Option<&str>,
    deployment: &str,
    expected_sandbox: &str,
    expected_generation: &str,
) -> bool {
    matches!(owner, Some(owner) if owner != deployment)
        || matches!(sandbox, Some(sandbox) if sandbox != expected_sandbox)
        || matches!(generation, Some(generation) if generation != expected_generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_object_matches_rule(name, uid, expected_name, expected_uid, result)))]
pub fn home_annotation_object_matches(
    name: &str,
    uid: Option<&str>,
    expected_name: &str,
    expected_uid: &str,
) -> bool {
    name == expected_name && matches!(uid, Some(uid) if uid == expected_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_retry_conflict_rule(code, reason, remaining, result)))]
pub fn home_annotation_retry_conflict(code: u16, reason: &str, remaining: u8) -> bool {
    code == 409 && reason == "Conflict" && remaining > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeAnnotationOriginIdentity<'a> {
    pub claim_uid: &'a str,
    pub claim_name: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub sandbox_uid: &'a str,
    pub pvc_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_retains_original_identity_rule(origin, expected, result)))]
pub fn home_annotation_retains_original_identity(
    origin: HomeAnnotationOriginIdentity<'_>,
    expected: HomeAnnotationOriginIdentity<'_>,
) -> bool {
    origin.claim_uid == expected.claim_uid
        && origin.claim_name == expected.claim_name
        && match (origin.sandbox_name, expected.sandbox_name) {
            (Some(origin), Some(expected)) => origin == expected,
            (None, None) => true,
            _ => false,
        }
        && origin.sandbox_uid == expected.sandbox_uid
        && origin.pvc_uid == expected.pvc_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_has_claim_version_rule(version, result)))]
pub fn home_annotation_has_claim_version(version: &str) -> bool {
    !version.is_empty()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeAnnotationAction<'a> {
    Reuse,
    ValidateThenReuse(&'a str),
    ValidateThenPatch(&'a str),
    Patch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_action_rule(published, expected, sandbox, identity_present, result)))]
pub fn home_annotation_action<'a>(
    published: Option<&'a str>,
    expected: &str,
    sandbox: bool,
    identity_present: bool,
) -> HomeAnnotationAction<'a> {
    match published {
        Some(text) if text == expected => {
            if !sandbox || identity_present {
                HomeAnnotationAction::Reuse
            } else {
                HomeAnnotationAction::Patch
            }
        }
        Some(text) if sandbox => HomeAnnotationAction::ValidateThenPatch(text),
        Some(text) => HomeAnnotationAction::ValidateThenReuse(text),
        None => HomeAnnotationAction::Patch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_annotation_visible_rule(published, expected, sandbox, identity_present, result)))]
pub fn home_annotation_visible(
    published: Option<&str>,
    expected: &str,
    sandbox: bool,
    identity_present: bool,
) -> bool {
    matches!(published, Some(text) if text == expected) && (!sandbox || identity_present)
}
