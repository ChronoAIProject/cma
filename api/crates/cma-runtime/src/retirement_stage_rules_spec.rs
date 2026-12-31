verus! {
    pub open spec fn retirement_private_directory_rule(mode: u32, owner: u32, effective: u32, allowed: bool) -> bool {
        allowed <==> effective == owner && mode & 0o077 == 0
    }

    pub open spec fn stage_remaining_bytes_rule(limit: u64, length: u64, remaining: Option<u64>) -> bool {
        &&& (remaining is Some <==> length <= limit)
        &&& (remaining is Some ==> length as int + remaining.unwrap() as int == limit)
    }

    pub open spec fn manifest_capacity_rule(error: ManifestWriteError, maximum: u64, minimum: Option<u128>) -> bool {
        &&& (minimum is Some <==> error is FileTooLarge)
        &&& (minimum is Some ==> minimum.unwrap() as int == maximum as int + 1)
    }

    pub open spec fn artifact_created_rule(status: i32, created: bool) -> bool {
        created <==> status == 0
    }
}
