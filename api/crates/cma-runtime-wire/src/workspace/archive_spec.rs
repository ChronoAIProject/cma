verus! {
pub open spec fn archive_component_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == b'.' || byte == b'_' || byte == b'-'
}
pub open spec fn archive_component_rule(bytes: Seq<u8>) -> bool {
    &&& 1 <= bytes.len() <= 100
    &&& !(bytes.len() == 1 && bytes[0] == b'.')
    &&& !(bytes.len() == 2 && bytes[0] == b'.' && bytes[1] == b'.')
    &&& forall |i: int| 0 <= i < bytes.len() ==> archive_component_byte(#[trigger] bytes[i])
}
pub open spec fn valid_commit_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 40 && forall |i: int| 0 <= i < bytes.len() ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
}
pub open spec fn archive_parts_rule(repo: Seq<u8>, sep: int) -> bool {
    &&& 19 <= sep < repo.len()
    &&& forall |i: int| 0 <= i < 19 ==> #[trigger] repo[i] == b"https://github.com/"@[i]
    &&& forall |i: int| 19 <= i < sep ==> #[trigger] repo[i] != b'/'
    &&& repo[sep] == b'/'
    &&& archive_component_rule(repo.subrange(19, sep))
    &&& archive_component_rule(repo.subrange(sep + 1, repo.len() as int))
}
pub open spec fn archive_locator_rule(repo: Seq<u8>, commit: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        Some(sep) => valid_commit_rule(commit) && archive_parts_rule(repo, sep as int),
        None => !valid_commit_rule(commit) || !(exists |sep: int| archive_parts_rule(repo, sep)),
    }
}
}
