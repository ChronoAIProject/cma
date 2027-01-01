use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn worktree_add_operation_text(workspace: Seq<char>, worktree: Seq<char>) -> Seq<char> {
    "worktree:"@ + workspace + ":"@ + worktree + ":add:v1"@
}

#[verifier::prophetic]
pub open spec fn worktree_add_digest_available<Digest: FnOnce() -> String>(
    stored: &str, workspace: &str, worktree: &str, digest: Digest,
) -> bool {
    stored@ == worktree_add_operation_text(workspace@, worktree@) ==> {
        &&& digest.requires(())
        &&& exists|computed: String| #[trigger] digest.ensures((), computed)
        &&& forall|left: String, right: String|
            #[trigger] digest.ensures((), left) && #[trigger] digest.ensures((), right)
                ==> left@ == right@
    }
}

#[verifier::prophetic]
pub open spec fn worktree_add_receipt_rule<Digest: FnOnce() -> String>(
    stored: &str, workspace: &str, worktree: &str, expected: &str, digest: Digest, matches: bool,
) -> bool {
    if stored@ != worktree_add_operation_text(workspace@, worktree@) {
        !matches
    } else {
        exists|computed: String| #[trigger] digest.ensures((), computed)
            && matches == (expected@ == computed@)
    }
}

pub open spec fn recorded_worktree_home() -> Seq<u8> {
    seq![b'/', b'h', b'o', b'm', b'e', b'/', b'c', b'm', b'a', b'/']
}

pub open spec fn recorded_worktree_separator() -> Seq<u8> {
    "/.worktrees/".spec_bytes()
}

pub open spec fn recorded_worktree_workspace_rule(path: &[u8], worktree: &[u8], workspace: Option<&[u8]>) -> bool {
    let home = recorded_worktree_home();
    let separator = recorded_worktree_separator();
    let end = path@.len() as int - worktree@.len() as int;
    let start = end - separator.len() as int;
    let valid = start > home.len() && path@.take(home.len() as int) == home
        && path@.subrange(start, end) == separator && path@.skip(end) == worktree@;
    if valid {
        workspace is Some && (workspace->0)@ == path@.subrange(home.len() as int, start)
    } else {
        workspace is None
    }
}

pub open spec fn worktree_digest_length_rule(length: usize, bytes: [u8; 4]) -> bool {
    let decoded = (((bytes[0] as int * 256 + bytes[1] as int) * 256 + bytes[2] as int) * 256)
        + bytes[3] as int;
    decoded == if length > 0xffff_ffff { 0xffff_ffff } else { length as int }
}

pub open spec fn worktree_digest_frame(original: &str, frame: ([u8; 4], &[u8])) -> bool {
    frame.1@ == original.spec_bytes() && worktree_digest_length_rule(frame.1@.len() as usize, frame.0)
}

pub open spec fn worktree_digest_inputs_rule(
    workspace: &str, worktree: &str, base: &str, result: (&[u8], [([u8; 4], &[u8]); 3]),
) -> bool {
    &&& result.0@ == "chrono.worktree.add.v1\0".spec_bytes()
    &&& worktree_digest_frame(workspace, result.1[0])
    &&& worktree_digest_frame(worktree, result.1[1])
    &&& worktree_digest_frame(base, result.1[2])
}

} // verus!
