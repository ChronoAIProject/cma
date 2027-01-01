use cma_conversation_service::file_rename_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};

verus! {

proof fn ascii_bytes(value: &str)
    requires is_ascii_chars(value@),
    ensures
        value.spec_bytes().len() == value@.len(),
        forall |i: int| 0 <= i < value@.len() ==>
            #[trigger] value.spec_bytes()[i] == (value@[i] as u32) as u8,
{
    is_ascii_chars_encode_utf8(value@);
}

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
        assert(is_ascii_chars("file_name_taken: note"@));
        ascii_bytes("file_name_taken: note");
        reveal_strlit("filesystem_permission: parent");
        assert(is_ascii_chars("filesystem_permission: parent"@));
        ascii_bytes("filesystem_permission: parent");
        reveal_strlit("other file_name_taken: note");
        assert(is_ascii_chars("other file_name_taken: note"@));
        ascii_bytes("other file_name_taken: note");
        reveal_strlit("file_name_taken");
        assert(is_ascii_chars("file_name_taken"@));
        ascii_bytes("file_name_taken");
        reveal_strlit("file_name_taken:");
        assert(is_ascii_chars("file_name_taken:"@));
        ascii_bytes("file_name_taken:");
        reveal_strlit("filesystem_permission:");
        assert(is_ascii_chars("filesystem_permission:"@));
        ascii_bytes("filesystem_permission:");
        let taken_text = "file_name_taken: note".spec_bytes();
        let directory_text = "filesystem_permission: parent".spec_bytes();
        let embedded_text = "other file_name_taken: note".spec_bytes();
        let incomplete_text = "file_name_taken".spec_bytes();
        let name_prefix = "file_name_taken:".spec_bytes();
        let directory_prefix = "filesystem_permission:".spec_bytes();

        assert forall |i: int| 0 <= i < name_prefix.len()
            implies #[trigger] name_prefix[i] == taken_text[i] by {
            assert("file_name_taken:"@[i] == "file_name_taken: note"@[i]);
        };
        assert forall |i: int| 0 <= i < directory_prefix.len()
            implies #[trigger] directory_prefix[i] == directory_text[i] by {
            assert("filesystem_permission:"@[i] == "filesystem_permission: parent"@[i]);
        };
        assert(name_prefix[4] != directory_text[4]);
        assert(name_prefix[0] != embedded_text[0] && directory_prefix[0] != embedded_text[0]);
        assert(incomplete_text.len() < name_prefix.len() && incomplete_text.len() < directory_prefix.len());
    }
    assert(taken == RenameRejection::NameTaken && directory == RenameRejection::DirectoryPermission && embedded == RenameRejection::Delegate && incomplete == RenameRejection::Delegate); // checks file_rename_rejection_rule with only_the_original_rejection_prefixes_have_rename_specific_errors in file_rename_rules::only_the_original_rejection_prefixes_have_rename_specific_errors
}

}
