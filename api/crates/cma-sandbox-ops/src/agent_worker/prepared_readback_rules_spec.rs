use cma_sandbox_domain::status::WorktreeStatus;

verus! {

pub open spec fn prepared_attachment_fields(frame: &PreparedAttachmentFrame<'_>) ->
    (i64, Seq<char>, u64, Seq<char>, Seq<char>, u64, Seq<char>, u64, Option<u128>)
{
    (frame.version, frame.runtime@, frame.generation, frame.boot@, frame.operation@, frame.fence,
        frame.conversation@, frame.conversation_generation, frame.stream)
}

pub open spec fn prepared_attachment_unchanged_rule(
    before: &PreparedAttachmentFrame<'_>, after: &PreparedAttachmentFrame<'_>, same: bool,
) -> bool {
    same <==> prepared_attachment_fields(before) == prepared_attachment_fields(after)
}

pub open spec fn prepared_worktree_fields(frame: &PreparedWorktreeFrame<'_>) ->
    (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, WorktreeStatus, Option<Seq<char>>, u64)
{
    (frame.id@, frame.workspace@, frame.sandbox@, frame.owner@, frame.name@, frame.path@,
        frame.branch@, frame.base_commit@, frame.status,
        match frame.agent { Some(agent) => Some(agent@), None => None },
        frame.revision)
}

pub open spec fn prepared_worktree_unchanged_rule(
    before: &PreparedWorktreeFrame<'_>, after: &PreparedWorktreeFrame<'_>, same: bool,
) -> bool {
    same <==> prepared_worktree_fields(before) == prepared_worktree_fields(after)
}

pub open spec fn prepared_readback_rule(
    attachment: (&PreparedAttachmentFrame<'_>, &PreparedAttachmentFrame<'_>),
    worktree: (&PreparedWorktreeFrame<'_>, &PreparedWorktreeFrame<'_>),
    same: bool,
) -> bool {
    same <==> (
        prepared_attachment_fields(attachment.0),
        prepared_worktree_fields(worktree.0),
    ) == (
        prepared_attachment_fields(attachment.1),
        prepared_worktree_fields(worktree.1),
    )
}

}
