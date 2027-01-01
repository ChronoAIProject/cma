use cma_conversation_service::file_rename_rules::*;
use vstd::prelude::*;

verus! {


pub fn only_enabled_rename_reaches_destination_validation() {
    let disabled = file_rename_enabled(false);
    let enabled = file_rename_enabled(true);
    assert(!disabled && enabled); // checks file_rename_enabled_rule with only_enabled_rename_reaches_destination_validation in file_rename_rules::only_enabled_rename_reaches_destination_validation
}

pub fn only_the_original_rejection_prefixes_have_rename_specific_errors() {
    let taken = file_rename_rejection("file_name_taken: note");
    let directory = file_rename_rejection("filesystem_permission: parent");
    let embedded = file_rename_rejection("other file_name_taken: note");
    let incomplete = file_rename_rejection("file_name_taken");
    proof {
        reveal_strlit("file_name_taken: note");
        vstd::string::is_ascii_spec_bytes("file_name_taken: note");
        reveal_strlit("filesystem_permission: parent");
        vstd::string::is_ascii_spec_bytes("filesystem_permission: parent");
        reveal_strlit("other file_name_taken: note");
        vstd::string::is_ascii_spec_bytes("other file_name_taken: note");
        reveal_strlit("file_name_taken");
        vstd::string::is_ascii_spec_bytes("file_name_taken");
        reveal_strlit("file_name_taken:");
        vstd::string::is_ascii_spec_bytes("file_name_taken:");
        reveal_strlit("filesystem_permission:");
        vstd::string::is_ascii_spec_bytes("filesystem_permission:");
    }
    assert(taken == RenameRejection::NameTaken && directory == RenameRejection::DirectoryPermission && embedded == RenameRejection::Delegate && incomplete == RenameRejection::Delegate); // checks file_rename_rejection_rule with only_the_original_rejection_prefixes_have_rename_specific_errors in file_rename_rules::only_the_original_rejection_prefixes_have_rename_specific_errors
}

}
