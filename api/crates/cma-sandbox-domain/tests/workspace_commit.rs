use cma_sandbox_domain::workspace_commit::valid_workspace_commit;

#[test]
fn retained_workspace_commit_supports_both_hex_lengths() {
    let sha1 = "019AFcde".repeat(5);
    let sha256 = "019AFcde".repeat(8);
    assert!(valid_workspace_commit(&sha1));
    assert!(valid_workspace_commit(&sha256));
    assert!(!valid_workspace_commit(&sha1[..39]));
    assert!(!valid_workspace_commit(&sha256[..63]));
    assert!(!valid_workspace_commit(&"0".repeat(41)));
    assert!(!valid_workspace_commit(&format!("{}g", &sha1[..39])));
    assert!(!valid_workspace_commit(&format!("{}é", &sha1[..38])));
}
