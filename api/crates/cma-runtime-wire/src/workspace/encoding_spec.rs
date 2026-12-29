use crate::byte_sink::{be_u32, be_u64, framed_u32, tagged_u32};
use vstd::utf8::encode_utf8;
verus! {
pub open spec fn connection_bytes(connection: &Option<String>) -> Seq<u8> {
    match connection { None => Seq::empty(), Some(text) => framed_u32(encode_utf8(text@)) }
}
pub open spec fn reference_bytes(reference: &Option<String>) -> Seq<u8> {
    tagged_u32(match reference { None => None, Some(text) => Some(encode_utf8(text@)) })
}
pub open spec fn source_bytes(source: &WorkspaceSource) -> Seq<u8> {
    match source {
        WorkspaceSource::Clone { url, reference } => seq![1u8] + framed_u32(encode_utf8(url@)) + reference_bytes(reference),
        WorkspaceSource::Init => seq![2u8],
        WorkspaceSource::RepositorySnapshot { url, reference } => seq![3u8] + framed_u32(encode_utf8(url@)) + reference_bytes(reference),
        WorkspaceSource::PublicRepositorySnapshot { url, commit } => seq![4u8] + framed_u32(encode_utf8(url@)) + framed_u32(encode_utf8(commit@)),
    }
}
pub open spec fn command_count(commands: Seq<String>) -> u32 {
    if commands.len() > u32::MAX { u32::MAX } else { commands.len() as u32 }
}
pub open spec fn command_frame_prefix(commands: Seq<String>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() }
    else { command_frame_prefix(commands, (count - 1) as nat) + framed_u32(encode_utf8(commands[count - 1]@)) }
}
pub open spec fn prepare_bytes(request: &WorkspaceRequest) -> Seq<u8> {
    b"chrono.workspace.prepare.v2\0"@ + be_u32(request.clone_depth)
        + framed_u32(encode_utf8(request.workspace_id@)) + framed_u32(encode_utf8(request.name@))
        + source_bytes(&request.source) + connection_bytes(&request.repository_connection_id)
}
pub open spec fn setup_bytes(request: &WorkspaceSetupRequest) -> Seq<u8> {
    b"chrono.workspace.setup.v2\0"@ + framed_u32(encode_utf8(request.workspace_id@)) + framed_u32(encode_utf8(request.name@))
        + be_u64(request.timeout_seconds) + be_u64(request.total_timeout_seconds) + be_u32(request.output_limit_bytes)
        + be_u32(command_count(request.commands@)) + command_frame_prefix(request.commands@, request.commands@.len())
}
pub open spec fn remove_bytes(request: &WorkspaceRemoveRequest) -> Seq<u8> {
    b"chrono.workspace.remove.v1\0"@ + framed_u32(encode_utf8(request.workspace_id@)) + framed_u32(encode_utf8(request.name@))
}
pub open spec fn add_worktree_bytes(request: &WorktreeRequest) -> Seq<u8> {
    b"chrono.worktree.add.v1\0"@ + framed_u32(encode_utf8(request.workspace@)) + framed_u32(encode_utf8(request.name@)) + framed_u32(encode_utf8(request.base@))
}
pub open spec fn remove_worktree_bytes(request: &WorktreeRef) -> Seq<u8> {
    b"chrono.worktree.remove.v1\0"@ + framed_u32(encode_utf8(request.workspace@)) + framed_u32(encode_utf8(request.name@))
}
pub open spec fn encode_prepare_rule(before: Seq<u8>, after: Seq<u8>, request: &WorkspaceRequest) -> bool { after =~= before + prepare_bytes(request) }
pub open spec fn encode_source_rule(before: Seq<u8>, after: Seq<u8>, source: &WorkspaceSource) -> bool { after =~= before + source_bytes(source) }
pub open spec fn encode_reference_rule(before: Seq<u8>, after: Seq<u8>, reference: &Option<String>) -> bool { after =~= before + reference_bytes(reference) }
pub open spec fn encode_setup_rule(before: Seq<u8>, after: Seq<u8>, request: &WorkspaceSetupRequest) -> bool { after =~= before + setup_bytes(request) }
pub open spec fn encode_commands_rule(before: Seq<u8>, after: Seq<u8>, commands: Seq<String>) -> bool { after =~= before + be_u32(command_count(commands)) + command_frame_prefix(commands, commands.len()) }
pub open spec fn encode_remove_rule(before: Seq<u8>, after: Seq<u8>, request: &WorkspaceRemoveRequest) -> bool { after =~= before + remove_bytes(request) }
pub open spec fn encode_add_worktree_rule(before: Seq<u8>, after: Seq<u8>, request: &WorktreeRequest) -> bool { after =~= before + add_worktree_bytes(request) }
pub open spec fn encode_remove_worktree_rule(before: Seq<u8>, after: Seq<u8>, request: &WorktreeRef) -> bool { after =~= before + remove_worktree_bytes(request) }
}
