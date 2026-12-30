use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn github_recorded_scope_result(active:bool, catalog:bool, scopes:bool, result:bool) -> bool {
    result == (active && catalog && scopes)
}

pub open spec fn github_scope_agreement_result(recorded:bool, observed:bool, result:Option<bool>) -> bool {
    &&& recorded != observed ==> result is None
    &&& recorded == observed ==> result == Some(observed)
}

pub open spec fn github_repository_result(public_write:bool, name_matches:bool, disabled:bool,
    private:bool, archived:bool, push:bool, result:bool) -> bool
{
    !result == (!name_matches || disabled || public_write && (private || archived || !push))
}

pub open spec fn github_reference_result(pinned:Option<&str>, requested:Option<&str>,
    default:&str, result:Option<&str>) -> bool
{
    let reference = if pinned is Some { pinned->0 } else if requested is Some { requested->0 } else { default };
    let valid = 0 < reference.spec_bytes().len() <= 255;
    &&& valid ==> result == Some(reference)
    &&& !valid ==> result is None
}

pub open spec fn github_commit_hex(byte:u8) -> bool {
    (b'0' <= byte <= b'9') || (b'a' <= byte <= b'f') || (b'A' <= byte <= b'F')
}

pub open spec fn github_commit_fold(byte: u8) -> int {
    if b'A' <= byte <= b'Z' { byte as int + 32 } else { byte as int }
}

pub open spec fn github_commit_pin_byte(pinned: Option<&[u8]>, i: int, byte: u8) -> bool {
    pinned is Some ==> github_commit_fold(pinned->0@[i]) == github_commit_fold(byte)
}

pub open spec fn github_commit_result(value: &[u8], pinned: Option<&[u8]>, result: bool) -> bool {
    let oid_length = value@.len() == 40 || value@.len() == 64;
    let hex = forall|i:int| 0 <= i < value@.len() ==> github_commit_hex(#[trigger] value@[i]);
    let same_pin = (pinned is Some ==> pinned->0@.len() == value@.len())
        && (forall|i:int| 0 <= i < value@.len() ==> github_commit_pin_byte(pinned, i, #[trigger] value@[i]));
    &&& result ==> oid_length && same_pin
    &&& result ==> hex
    &&& oid_length && hex && same_pin ==> result
}

}
