use cma_conversation_service::file_rename_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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
        let taken_text = "file_name_taken: note".spec_bytes();
        assert(vstd::utf8::encode_utf8("file_name_taken: note"@) =~= seq![102u8, 105, 108, 101, 95, 110, 97, 109, 101, 95, 116, 97, 107, 101, 110, 58, 32, 110, 111, 116, 101]) by (compute);
        reveal_strlit("filesystem_permission: parent");
        let directory_text = "filesystem_permission: parent".spec_bytes();
        assert(vstd::utf8::encode_utf8("filesystem_permission: parent"@) =~= seq![102u8, 105, 108, 101, 115, 121, 115, 116, 101, 109, 95, 112, 101, 114, 109, 105, 115, 115, 105, 111, 110, 58, 32, 112, 97, 114, 101, 110, 116]) by (compute);
        reveal_strlit("other file_name_taken: note");
        let embedded_text = "other file_name_taken: note".spec_bytes();
        assert(vstd::utf8::encode_utf8("other file_name_taken: note"@) =~= seq![111u8, 116, 104, 101, 114, 32, 102, 105, 108, 101, 95, 110, 97, 109, 101, 95, 116, 97, 107, 101, 110, 58, 32, 110, 111, 116, 101]) by (compute);
        reveal_strlit("file_name_taken");
        let incomplete_text = "file_name_taken".spec_bytes();
        assert(vstd::utf8::encode_utf8("file_name_taken"@) =~= seq![102u8, 105, 108, 101, 95, 110, 97, 109, 101, 95, 116, 97, 107, 101, 110]) by (compute);
        reveal_strlit("file_name_taken:");
        let name_prefix = "file_name_taken:".spec_bytes();
        assert(vstd::utf8::encode_utf8("file_name_taken:"@) =~= seq![102u8, 105, 108, 101, 95, 110, 97, 109, 101, 95, 116, 97, 107, 101, 110, 58]) by (compute);
        reveal_strlit("filesystem_permission:");
        let directory_prefix = "filesystem_permission:".spec_bytes();
        assert(vstd::utf8::encode_utf8("filesystem_permission:"@) =~= seq![102u8, 105, 108, 101, 115, 121, 115, 116, 101, 109, 95, 112, 101, 114, 109, 105, 115, 115, 105, 111, 110, 58]) by (compute);

        assert forall |i: int| 0 <= i < name_prefix.len()
            implies #[trigger] name_prefix[i] == taken_text[i] by {
            assert(name_prefix == taken_text.subrange(0, name_prefix.len() as int));
        };
        assert forall |i: int| 0 <= i < directory_prefix.len()
            implies #[trigger] directory_prefix[i] == directory_text[i] by {
            assert(directory_prefix == directory_text.subrange(0, directory_prefix.len() as int));
        };
        assert(name_prefix[4] != directory_text[4]);
        assert(name_prefix[0] != embedded_text[0] && directory_prefix[0] != embedded_text[0]);
        assert(incomplete_text.len() < name_prefix.len() && incomplete_text.len() < directory_prefix.len());
    }
    assert(taken == RenameRejection::NameTaken && directory == RenameRejection::DirectoryPermission && embedded == RenameRejection::Delegate && incomplete == RenameRejection::Delegate); // checks file_rename_rejection_rule with only_the_original_rejection_prefixes_have_rename_specific_errors in file_rename_rules::only_the_original_rejection_prefixes_have_rename_specific_errors
}

}
