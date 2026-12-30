use super::{
    WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource, WorktreeRef,
    WorktreeRequest,
};
use crate::byte_sink::{append_u32, append_u64, field_u32, optional_field_u32, ByteSink};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("encoding_spec.rs");

// Rule — Write the exact workspace preparation frame, including the conditional connection suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_prepare_rule(old(sink).written(), final(sink).written(), request)))]
pub fn encode_prepare(request: &WorkspaceRequest, sink: &mut impl ByteSink) {
    sink.append(b"chrono.workspace.prepare.v2\0");
    append_u32(sink, request.clone_depth);
    field_u32(sink, request.workspace_id.as_str());
    field_u32(sink, request.name.as_str());
    encode_source(&request.source, sink);
    if let Some(connection) = &request.repository_connection_id {
        field_u32(sink, connection.as_str());
    }
}

// Rule — Encode the exact source discriminant and fields of that source variant.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_source_rule(old(sink).written(), final(sink).written(), source)))]
pub fn encode_source(source: &WorkspaceSource, sink: &mut impl ByteSink) {
    match source {
        WorkspaceSource::RepositorySnapshot { url, reference } => {
            sink.append(&[3]);
            field_u32(sink, url.as_str());
            encode_reference(reference, sink);
        }
        WorkspaceSource::PublicRepositorySnapshot { url, commit } => {
            sink.append(&[4]);
            field_u32(sink, url.as_str());
            field_u32(sink, commit.as_str());
        }
        WorkspaceSource::Clone { url, reference } => {
            sink.append(&[1]);
            field_u32(sink, url.as_str());
            encode_reference(reference, sink);
        }
        WorkspaceSource::Init => sink.append(&[2]),
    }
}

// Rule — Encode the source reference with one presence byte and four-byte text framing.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_reference_rule(old(sink).written(), final(sink).written(), reference)))]
pub fn encode_reference(reference: &Option<String>, sink: &mut impl ByteSink) {
    match reference {
        Some(value) => optional_field_u32(sink, Some(value.as_str())),
        None => optional_field_u32(sink, None),
    }
}

// Rule — Encode the configured workspace setup identity, limits and all commands in order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_setup_rule(old(sink).written(), final(sink).written(), request)))]
pub fn encode_setup(request: &WorkspaceSetupRequest, sink: &mut impl ByteSink) {
    sink.append(b"chrono.workspace.setup.v2\0");
    field_u32(sink, request.workspace_id.as_str());
    field_u32(sink, request.name.as_str());
    append_u64(sink, request.timeout_seconds);
    append_u64(sink, request.total_timeout_seconds);
    append_u32(sink, request.output_limit_bytes);
    encode_commands(&request.commands, sink);
}

// Rule — Write a saturated command count and every four-byte-framed command, in order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_commands_rule(old(sink).written(), final(sink).written(), commands@)))]
pub fn encode_commands(commands: &[String], sink: &mut impl ByteSink) {
    let len = if commands.len() > u32::MAX as usize {
        u32::MAX
    } else {
        commands.len() as u32
    };
    append_u32(sink, len);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= commands.len(),
        len == command_count(commands@),
        sink.written() == old(sink).written() + be_u32(len) + command_frame_prefix(commands@, index as nat),
        decreases commands.len() - index
    ))]
    while index < commands.len() {
        field_u32(sink, commands[index].as_str());
        index += 1;
    }
}

// Rule — Write the workspace removal frame for the supplied workspace and name.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_remove_rule(old(sink).written(), final(sink).written(), request)))]
pub fn encode_remove(request: &WorkspaceRemoveRequest, sink: &mut impl ByteSink) {
    sink.append(b"chrono.workspace.remove.v1\0");
    field_u32(sink, request.workspace_id.as_str());
    field_u32(sink, request.name.as_str());
}

// Rule — Write the worktree creation frame with workspace, name and base in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_add_worktree_rule(old(sink).written(), final(sink).written(), request)))]
pub fn encode_add_worktree(request: &WorktreeRequest, sink: &mut impl ByteSink) {
    sink.append(b"chrono.worktree.add.v1\0");
    field_u32(sink, request.workspace.as_str());
    field_u32(sink, request.name.as_str());
    field_u32(sink, request.base.as_str());
}

// Rule — Write the worktree removal frame for the supplied workspace and name.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_remove_worktree_rule(old(sink).written(), final(sink).written(), request)))]
pub fn encode_remove_worktree(request: &WorktreeRef, sink: &mut impl ByteSink) {
    sink.append(b"chrono.worktree.remove.v1\0");
    field_u32(sink, request.workspace.as_str());
    field_u32(sink, request.name.as_str());
}
