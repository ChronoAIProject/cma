verus! {

pub open spec fn publication_identity(head: PublicationHead) -> (
    Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>,
) {
    (
        head.agent@, head.owner@, head.sandbox@, head.workspace@,
        head.created_at@, head.creation_key@, head.creation_fingerprint@, head.creation_worktree@,
    )
}

pub open spec fn publication_head_rule(
    current: PublicationHead, next: PublicationHead, rows: u64, valid: bool,
) -> bool {
    valid == (publication_identity(current) == publication_identity(next)
        && next.revision >= current.revision && rows <= 64
        && next.sequence as int - current.sequence as int == rows)
}

pub open spec fn publication_stamp_rule(stamps: &[&str], valid: bool) -> bool {
    valid == (forall |i: int| 1 <= i < stamps@.len()
        ==> (#[trigger] stamps@[i])@ == stamps@[0]@)
}

}
