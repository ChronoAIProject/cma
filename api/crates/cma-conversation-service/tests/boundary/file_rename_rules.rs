use cma_conversation_service::file_rename_rules::*;


#[test]
fn only_enabled_rename_reaches_destination_validation() {
    let disabled = file_rename_enabled(false);
    let enabled = file_rename_enabled(true);
    assert!(!disabled && enabled);
}

#[test]
fn only_the_original_rejection_prefixes_have_rename_specific_errors() {
    let taken = file_rename_rejection(b"file_name_taken: note");
    let directory = file_rename_rejection(b"filesystem_permission: parent");
    let embedded = file_rename_rejection(b"other file_name_taken: note");
    let incomplete = file_rename_rejection(b"file_name_taken");
    assert!(taken == RenameRejection::NameTaken && directory == RenameRejection::DirectoryPermission && embedded == RenameRejection::Delegate && incomplete == RenameRejection::Delegate);
}
