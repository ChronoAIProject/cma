use crate::relay_auth_rules::relay_nonce_prefix_rule;

verus! {

pub open spec fn file_rename_enabled_rule(enabled: bool, allowed: bool) -> bool {
    let configuration_allows_rename = enabled;
    allowed == configuration_allows_rename
}

pub open spec fn file_rename_rejection_rule(detail: &[u8], result: RenameRejection) -> bool {
    let name_taken = relay_nonce_prefix_rule(detail, b"file_name_taken:", true);
    let directory = relay_nonce_prefix_rule(detail, b"filesystem_permission:", true);
    match result {
        RenameRejection::NameTaken => name_taken,
        RenameRejection::DirectoryPermission => !name_taken && directory,
        RenameRejection::Delegate => !name_taken && !directory,
    }
}

}
