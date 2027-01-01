use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn file_rename_enabled_rule(enabled: bool, allowed: bool) -> bool {
    let configuration_allows_rename = enabled;
    allowed == configuration_allows_rename
}

pub open spec fn rename_prefix(detail: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= detail.len()
        && forall |i: int| 0 <= i < prefix.len() ==> #[trigger] prefix[i] == detail[i]
}

pub open spec fn file_rename_rejection_rule(detail: &str, result: RenameRejection) -> bool {
    let name_taken = rename_prefix(detail.spec_bytes(), "file_name_taken:".spec_bytes());
    let directory = rename_prefix(detail.spec_bytes(), "filesystem_permission:".spec_bytes());
    match result {
        RenameRejection::NameTaken => name_taken,
        RenameRejection::DirectoryPermission => !name_taken && directory,
        RenameRejection::Delegate => !name_taken && !directory,
    }
}

}
