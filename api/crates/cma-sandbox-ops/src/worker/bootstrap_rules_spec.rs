verus! {
pub open spec fn bootstrap_authority_rule(provisioning: bool, target: &str, sandbox: &str, sandbox_resource: bool, provision: bool, executing: bool, origin: u64, fence: u64, operation: &str, credential_generation: Option<u64>, result: bool) -> bool {
    result == (provisioning && target@ == sandbox@ && sandbox_resource && provision && executing
        && 0 < origin <= fence && operation@.len() > 0 && credential_generation == Some(1))
}
pub open spec fn bootstrap_binding_rule(bound: Option<u64>, admitted: u64, result: bool) -> bool {
    result == (bound == Some(admitted))
}
pub open spec fn hex_byte(b: u8) -> bool {
    b'0' <= b <= b'9' || b'a' <= b <= b'f' || b'A' <= b <= b'F'
}
pub open spec fn commit_bytes_valid(commit: Seq<u8>) -> bool {
    (commit.len() == 40 || commit.len() == 64) && forall |j: int| 0 <= j < commit.len() ==> hex_byte(commit[j])
}
pub open spec fn commit_valid_rule(commit: &[u8], result: bool) -> bool {
    result == commit_bytes_valid(commit@)
}
pub open spec fn bootstrap_source_rule(source: BootstrapSource, actual: Option<&[u8]>, result: bool) -> bool {
    match source {
        BootstrapSource::PublicRepository => result,
        BootstrapSource::NoSource => result == actual.is_none(),
        BootstrapSource::Repository(reference) => result == (actual.is_some() && (reference.is_none()
            || !commit_bytes_valid(reference.unwrap()@)
            || crate::review_rules::ascii_case_equal_rule(reference.unwrap(), actual.unwrap(), true))),
    }
}
pub open spec fn bootstrap_path_rule(actual: &str, expected: &str, result: bool) -> bool {
    result == (actual@ == expected@)
}
pub open spec fn bootstrap_image_rule(trigger: Option<&str>, profile: Option<&str>, desktop: bool, machine: bool, result: Option<BootstrapImage>) -> bool {
    let available = trigger.is_some() || profile.is_some();
    let selected = if trigger.is_some() { trigger.unwrap() } else { profile.unwrap() };
    match result {
        None => !available || (!desktop && !machine),
        Some(BootstrapImage::Desktop(image)) => available && desktop && image@ == selected@,
        Some(BootstrapImage::Machine(image)) => available && !desktop && machine && image@ == selected@,
    }
}
pub open spec fn lowercase_hex(b: u8) -> bool {
    b'0' <= b <= b'9' || b'a' <= b <= b'f'
}
pub open spec fn lowercase_commit_valid(commit: Seq<u8>) -> bool {
    (commit.len() == 40 || commit.len() == 64) && forall |j: int| 0 <= j < commit.len() ==> lowercase_hex(commit[j])
}
pub open spec fn lowercase_commit_rule(commit: &[u8], result: bool) -> bool {
    result == lowercase_commit_valid(commit@)
}
pub open spec fn snapshot_publication_rule(resolved: &[u8], reference: Option<&[u8]>, connection: bool, result: bool) -> bool {
    let pinned = reference.is_some() && commit_bytes_valid(reference.unwrap()@);
    result == (lowercase_commit_valid(resolved@)
        && (if pinned { crate::review_rules::ascii_case_equal_rule(resolved, reference.unwrap(), true) } else { !connection }))
}
pub open spec fn public_snapshot_publication_rule(resolved: &[u8], admitted: &[u8], profile_origin: InitialWorkspaceOrigin, parent_operation: Option<&str>, admitted_operation: &str, result: bool) -> bool {
    result == (lowercase_commit_valid(resolved@) && admitted@ =~= resolved@
        && profile_origin is Profile && parent_operation.is_some()
        && parent_operation.unwrap()@ == admitted_operation@)
}
pub open spec fn workspace_profile_origin_rule(first: Option<(&str,u32)>, id: &str, revision: u32, result: InitialWorkspaceOrigin) -> bool {
    let exact = first.is_some() && first.unwrap().0@ == id@ && first.unwrap().1 == revision;
    match result {
        InitialWorkspaceOrigin::Manual => first.is_none(),
        InitialWorkspaceOrigin::Profile => exact,
        InitialWorkspaceOrigin::Refused => first.is_some() && !exact,
    }
}
}
