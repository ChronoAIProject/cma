use cma_sandbox_ops::worker::bootstrap_rules::*;

verus! {
pub fn check_bootstrap_authority_rule(origin: u64, fence: u64, credential: Option<u64>) {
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
    assert(matches!(result, Some(BootstrapImage::Machine(image)) if image@ == trigger@)); // checks bootstrap_image_rule with check_bootstrap_image_rule in bootstrap::bootstrap_image_rule
    let accepted = bootstrap_image(None, Some("profile"), true, false);
    assert(matches!(accepted, Some(BootstrapImage::Desktop(image)) if image@ == "profile"@));
    let refused = bootstrap_image(Some("trigger"), Some("profile"), false, false);
    assert(refused.is_none());
}
}
