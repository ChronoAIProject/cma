use cma_sandbox_domain::workspace_commit::valid_workspace_commit;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_commit(value: &str) {
    let accepted = valid_workspace_commit(value);
    let ghost bytes = value.spec_bytes();
    assert(accepted ==> bytes.len() == 40 || bytes.len() == 64); // checks workspace_commit_shape with check_workspace_commit in workspace_commit::retained_workspace_commit_supports_both_hex_lengths
    assert(accepted ==> forall |i: int| 0 <= i < bytes.len()
        ==> (48 <= #[trigger] bytes[i] <= 57 || 65 <= bytes[i] <= 70 || 97 <= bytes[i] <= 102));
    let blank = valid_workspace_commit("");
    assert(!blank);
}

}
