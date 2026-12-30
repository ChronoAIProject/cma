use cma_sandbox_ops::worker::bootstrap_rules::*;

verus! {
pub fn check_bootstrap_authority_rule(origin: u64, fence: u64, credential: Option<u64>) {
    proof { reveal_strlit("op"); reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let result = bootstrap_authority(true, "sandbox", "sandbox", true, true, true, origin, fence, "op", credential);
    assert(result ==> origin > 0 && origin <= fence && credential == Some(1));
    let accepted = bootstrap_authority(true, "sandbox", "sandbox", true, true, true, 6, 7, "op", Some(1));
    assert(accepted);
    let refused = bootstrap_authority(true, "foreign", "sandbox", true, true, true, 6, 7, "op", Some(1));
    assert(!refused); // checks bootstrap_authority_rule with check_bootstrap_authority_rule in bootstrap::bootstrap_authority_rule
}
pub fn check_bootstrap_binding_rule(bound: Option<u64>, admitted: u64) {
    let result = bootstrap_binding(bound, admitted);
    assert(result ==> bound == Some(admitted));
    let accepted = bootstrap_binding(Some(7), 7);
    assert(accepted);
    let refused = bootstrap_binding(None, 7);
    assert(!refused); // checks bootstrap_binding_rule with check_bootstrap_binding_rule in bootstrap::bootstrap_binding_rule
}
pub fn check_commit_valid_rule(bytes: &[u8]) {
    let result = commit_valid(bytes);
    assert(result ==> bytes@.len() == 40 || bytes@.len() == 64);
    let valid = &[b'A'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> valid@[j] == b'A');
    let accepted = commit_valid(valid);
    assert(accepted); // checks commit_valid_rule with check_commit_valid_rule in bootstrap::commit_valid_rule
    let bad = &[b'g'; 40];
    assert(bad@.len() == 40 && bad@[0] == b'g');
    let refused = commit_valid(bad);
    assert(!refused);
}
pub fn check_bootstrap_source_rule(missing: Option<&[u8]>) {
    let result = bootstrap_source(BootstrapSource::NoSource, missing);
    assert(result ==> missing.is_none());
    let pin = &[b'A'; 40];
    let match_pin = &[b'a'; 40];
    let different = &[b'b'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> pin@[j] == b'A');
    assert(forall|j: int| 0 <= j < 40 ==> match_pin@[j] == b'a');
    assert(pin@.len() == 40 && different@.len() == 40 && pin@[0] == b'A' && different@[0] == b'b');
    let allowed = bootstrap_source(BootstrapSource::Repository(Some(pin)), Some(match_pin));
    assert(allowed);
    let refused = bootstrap_source(BootstrapSource::Repository(Some(pin)), Some(different));
    assert(!refused); // checks bootstrap_source_rule with check_bootstrap_source_rule in bootstrap::bootstrap_source_rule
}
pub fn check_bootstrap_path_rule(actual: &str, expected: &str) {
    let result = bootstrap_path(actual, expected);
    assert(result ==> actual@ == expected@);
    let expected = "/home/cma/work";
    let accepted = bootstrap_path(expected, expected);
    assert(accepted);
    let refused = bootstrap_path("/home/cma/foreign", expected);
    assert(!refused); // checks bootstrap_path_rule with check_bootstrap_path_rule in bootstrap::bootstrap_path_rule
}
pub fn check_bootstrap_image_rule(trigger: &str, profile: &str) {
    let result = bootstrap_image(Some(trigger), Some(profile), false, true);
    assert(match result { Some(BootstrapImage::Machine(image)) => image@ == trigger@, _ => false }); // checks bootstrap_image_rule with check_bootstrap_image_rule in bootstrap::bootstrap_image_rule
    let accepted = bootstrap_image(None, Some("profile"), true, false);
    assert(match accepted { Some(BootstrapImage::Desktop(image)) => image@ == "profile"@, _ => false });
    let refused = bootstrap_image(Some("trigger"), Some("profile"), false, false);
    assert(refused.is_none());
}
pub fn check_lowercase_commit_rule(commit: &[u8]) {
    let result = lowercase_commit(commit);
    assert(result ==> commit@.len() == 40 || commit@.len() == 64);
    let valid = &[b'a'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> valid@[j] == b'a');
    let result = lowercase_commit(valid);
    assert(result); // checks lowercase_commit_rule with check_lowercase_commit_rule in bootstrap::lowercase_commit_rule
    let uppercase = &[b'A'; 40];
    assert(uppercase@.len() == 40 && uppercase@[0] == b'A');
    let result = lowercase_commit(uppercase);
    assert(!result);
}
pub fn check_snapshot_publication_rule(resolved: &[u8], connection: bool) {
    let result = snapshot_publication(resolved, None, connection);
    assert(result ==> !connection);
    let lowercase = &[b'a'; 40];
    let uppercase = &[b'A'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> lowercase@[j] == b'a');
    assert(forall|j: int| 0 <= j < 40 ==> uppercase@[j] == b'A');
    let allowed = snapshot_publication(lowercase, Some(uppercase), true);
    assert(allowed);
    let refused = snapshot_publication(lowercase, None, true);
    assert(!refused); // checks snapshot_publication_rule with check_snapshot_publication_rule in bootstrap::snapshot_publication_rule
}
pub fn check_public_snapshot_publication_rule(
    resolved: &[u8], admitted: &[u8], profile: InitialWorkspaceOrigin, parent: Option<&str>, operation: &str,
) {
    proof { reveal_strlit("op"); reveal_strlit("other"); }
    let ghost origin = profile;
    let accepted = public_snapshot_publication(resolved, admitted, profile, parent, operation);
    assert(accepted ==> origin is Profile && parent.is_some() && parent.unwrap()@ == operation@
        && admitted@ =~= resolved@ && (resolved@.len() == 40 || resolved@.len() == 64));
    let allowed = &[b'a'; 40];
    let other = &[b'b'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> allowed@[j] == b'a' && other@[j] == b'b');
    assert(allowed@[0] == b'a' && other@[0] == b'b');
    assert(!(allowed@ =~= other@));
    let exact = public_snapshot_publication(allowed, allowed, InitialWorkspaceOrigin::Profile, Some("op"), "op");
    assert(exact);
    let foreign = public_snapshot_publication(allowed, allowed, InitialWorkspaceOrigin::Profile, Some("other"), "op");
    assert(!foreign);
    let manual = public_snapshot_publication(allowed, allowed, InitialWorkspaceOrigin::Manual, Some("op"), "op");
    assert(!manual);
    let absent = public_snapshot_publication(allowed, allowed, InitialWorkspaceOrigin::Profile, None, "op");
    assert(!absent);
    let bad = b"not-a-commit";
    let malformed = public_snapshot_publication(bad, bad, InitialWorkspaceOrigin::Profile, Some("op"), "op");
    assert(!malformed);
    let replaced = public_snapshot_publication(allowed, other, InitialWorkspaceOrigin::Profile, Some("op"), "op");
    assert(!replaced); // checks public_snapshot_publication_rule with check_public_snapshot_publication_rule in bootstrap::public_snapshot_publication_rule
}
pub fn check_workspace_profile_origin_rule(id: &str, revision: u32, first: Option<(&str,u32)>) {
    let result = workspace_profile_origin(first, id, revision);
    assert(result is Profile ==> first.is_some() && first.unwrap().0@ == id@ && first.unwrap().1 == revision);
    let allowed = workspace_profile_origin(Some(("profile", 7)), "profile", 7);
    assert(allowed is Profile);
    let refused = workspace_profile_origin(Some(("profile", 6)), "profile", 7);
    assert(refused is Refused); // checks workspace_profile_origin_rule with check_workspace_profile_origin_rule in bootstrap::workspace_profile_origin_rule
}
}
