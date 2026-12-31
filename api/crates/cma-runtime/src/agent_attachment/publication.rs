//! Files and effects selected for publishing an owner attachment.

use crate::attachment_rules::ATTACHMENT_RECORD;
use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_home_config_rule(parts, identity, allowed)))]
pub fn attachment_home_config<T>(parts: [Option<&[u8]>; 4], identity: &Option<T>) -> bool {
    let [Some(root), Some(home), Some(user), None] = parts else {
        return false;
    };
    identity.is_some()
        && exact_bytes(root, b"/")
        && exact_bytes(home, b"home")
        && exact_bytes(user, b"cma")
}

#[cfg_attr(verus_keep_ghost, verus_spec(mounted => ensures attachment_mount_row_rule(fields, mounted)))]
pub fn attachment_mount_row(fields: [Option<&str>; 5]) -> bool {
    crate::attachment_rules::attachment_mount_point(fields[4])
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures attachment_upload_gate_rule(validation, next)))]
pub fn attachment_upload_gate<E>(validation: Result<(), E>) -> Result<(), &'static str> {
    match validation {
        Ok(()) => Ok(()),
        Err(_) => Err("attachment metadata or content is invalid"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures attachment_destination_rule(agent, parts)))]
pub fn attachment_destination(agent: &str) -> [&str; 2] {
    ["attachments", agent]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentReplay<T, E> {
    CreateStage,
    Return(T),
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures attachment_replay_rule(observed, next)))]
pub fn attachment_replay<T, E>(observed: Result<Option<T>, E>) -> AttachmentReplay<T, E> {
    match observed {
        Ok(None) => AttachmentReplay::CreateStage,
        Ok(Some(receipt)) => AttachmentReplay::Return(receipt),
        Err(error) => AttachmentReplay::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(files => ensures attachment_stage_files_rule(payload, content, record, files)))]
pub fn attachment_stage_files<'a>(
    payload: &'a str,
    content: &'a [u8],
    record: &'a [u8],
) -> [(&'a str, &'a [u8]); 2] {
    [(payload, content), (ATTACHMENT_RECORD, record)]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentPublishEffect<'a> {
    SyncStage,
    Rename { from: &'a str, to: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures attachment_publish_effects_rule(stage, destination, effects)))]
pub fn attachment_publish_effects<'a>(
    stage: &'a str,
    destination: &'a str,
) -> [AttachmentPublishEffect<'a>; 2] {
    [
        AttachmentPublishEffect::SyncStage,
        AttachmentPublishEffect::Rename {
            from: stage,
            to: destination,
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentReadMode {
    Published,
    Concurrent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentReadError<E> {
    Missing(&'static str),
    Read(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(finalized => ensures attachment_readback_rule(mode, observed, finalized)))]
pub fn attachment_readback<T, E>(
    mode: AttachmentReadMode,
    observed: Result<Option<T>, E>,
) -> Result<T, AttachmentReadError<E>> {
    match observed {
        Ok(Some(receipt)) => Ok(receipt),
        Ok(None) => Err(AttachmentReadError::Missing(match mode {
            AttachmentReadMode::Published => "attachment publication disappeared",
            AttachmentReadMode::Concurrent => "attachment publication conflicts",
        })),
        Err(error) => Err(AttachmentReadError::Read(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentMkdir {
    SyncParent,
    UseExisting,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures attachment_mkdir_rule(status, kind, occupied, next)))]
pub fn attachment_mkdir(status: i64, kind: u32, occupied: u32) -> AttachmentMkdir {
    if crate::attachment_rules::attachment_fs_success(status) {
        AttachmentMkdir::SyncParent
    } else if kind == occupied {
        AttachmentMkdir::UseExisting
    } else {
        AttachmentMkdir::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures attachment_open_stage_rule(status, stage, name)))]
pub fn attachment_open_stage(status: i64, stage: &str) -> Option<&str> {
    if crate::attachment_rules::attachment_fs_success(status) {
        Some(stage)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures attachment_stage_prefix_rule(boot, attachment, parts)))]
pub fn attachment_stage_prefix<'a>(boot: &'a str, attachment: &'a str) -> [&'a str; 4] {
    [".upload-", boot, "-", attachment]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct AttachmentRecordFields<'a> {
    pub schema: u8,
    pub sandbox: &'a str,
    pub agent: &'a str,
    pub attachment: &'a str,
    pub name: &'a str,
    pub media: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures attachment_record_rule(sandbox, agent, attachment, name, media, size, sha256, fields)))]
pub fn attachment_record<'a>(
    sandbox: &'a str,
    agent: &'a str,
    attachment: &'a str,
    name: &'a str,
    media: &'a str,
    size: u64,
    sha256: &'a str,
) -> AttachmentRecordFields<'a> {
    AttachmentRecordFields {
        schema: 1,
        sandbox,
        agent,
        attachment,
        name,
        media,
        size,
        sha256,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures attachment_payload_open_rule(write, create, exclusive, open)))]
pub fn attachment_payload_open(write: i32, create: i32, exclusive: i32) -> (i32, u16) {
    let flags = write | create | exclusive;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((write | create) | exclusive == write | (create | exclusive)) by (bit_vector);
    }
    (flags, 0o600)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentWriteEffect<'a> {
    Write(&'a [u8]),
    SyncFile,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures attachment_file_effects_rule(content, effects)))]
pub fn attachment_file_effects(content: &[u8]) -> [AttachmentWriteEffect<'_>; 2] {
    [
        AttachmentWriteEffect::Write(content),
        AttachmentWriteEffect::SyncFile,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentDirectoryRole {
    Home,
    Child,
}

#[cfg_attr(verus_keep_ghost, verus_spec(opened => ensures attachment_open_directory_rule(role, observed, opened)))]
pub fn attachment_open_directory<T, E>(
    role: AttachmentDirectoryRole,
    observed: Result<T, E>,
) -> Result<T, &'static str> {
    match observed {
        Ok(file) => Ok(file),
        Err(_) => Err(match role {
            AttachmentDirectoryRole::Home => "attachment home is not a real directory",
            AttachmentDirectoryRole::Child => "attachment directory is missing or linked",
        }),
    }
}
