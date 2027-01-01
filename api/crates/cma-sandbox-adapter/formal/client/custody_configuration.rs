use cma_sandbox_adapter::permanent_custody::configuration_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_custody_absolute_path() {
    let root: &[u8] = &[b'/'];
    let dot: &[u8] = &[b'.'];
    let rooted: &[&[u8]] = &[root];
    let relative: &[&[u8]] = &[dot];
    proof {
        assert(root@ =~= seq![47u8]);
        assert(dot@ =~= seq![46u8]);
    }
    let accepted = custody_path_is_absolute(rooted);
    let rejected = custody_path_is_absolute(relative);
    let empty = custody_path_is_absolute(&[]);
    assert(accepted && !rejected && !empty); // checks custody_absolute_path_rule with check_custody_absolute_path in permanent_custody::custody_credential_path_components
}

pub fn check_custody_same_path() {
    let root: &[u8] = &[b'/'];
    let a: &[u8] = &[b'a'];
    let b: &[u8] = &[b'b'];
    let first: &[&[u8]] = &[root, a];
    let second: &[&[u8]] = &[root, b];
    let shorter: &[&[u8]] = &[root];
    proof {
        assert(a@ =~= seq![97u8]);
        assert(b@ =~= seq![98u8]);
        assert(a@ != b@) by { assert(a@[0] != b@[0]); }
    }
    let same = custody_paths_match(first, first);
    let different = custody_paths_match(first, second);
    let truncated = custody_paths_match(first, shorter);
    assert(same && !different && !truncated); // checks custody_same_path_rule with check_custody_same_path in permanent_custody::custody_credential_path_components
}

pub fn check_custody_config_paths() {
    let root: &[u8] = &[b'/'];
    let a: &[u8] = &[b'a'];
    let b: &[u8] = &[b'b'];
    let create: &[&[u8]] = &[root, a];
    let verify: &[&[u8]] = &[root, b];
    let relative: &[&[u8]] = &[a];
    proof {
        assert(root@ =~= seq![47u8]);
        assert(a@ =~= seq![97u8]);
        assert(b@ =~= seq![98u8]);
        assert(a@ != b@) by { assert(a@[0] != b@[0]); }
    }
    let separate = custody_config_paths_allowed(Some(create), verify);
    let alias = custody_config_paths_allowed(Some(verify), verify);
    let without_writer = custody_config_paths_allowed(None, verify);
    let relative_writer = custody_config_paths_allowed(Some(relative), verify);
    let relative_verifier = custody_config_paths_allowed(None, relative);
    assert(separate && !alias && without_writer && !relative_writer && !relative_verifier); // checks custody_config_paths_rule with check_custody_config_paths in permanent_custody::custody_constructor_compares_native_credential_paths
}

}
