//! Publish complete owner uploads without following mutable home symlinks.
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use cma_runtime::attachment_publication_plan::{
    attachment_destination, attachment_file_effects, attachment_home_config, attachment_mkdir,
    attachment_mount_row, attachment_open_directory, attachment_open_stage,
    attachment_payload_open, attachment_publish_effects, attachment_readback, attachment_record,
    attachment_replay, attachment_stage_files, attachment_stage_prefix, attachment_upload_gate,
    AttachmentDirectoryRole, AttachmentMkdir, AttachmentPublishEffect, AttachmentReadError,
    AttachmentReadMode, AttachmentReplay, AttachmentWriteEffect,
};
pub(crate) use cma_runtime::attachment_rules::STAGING_PROBES;
use cma_runtime::attachment_rules::{
    attachment_chunk, attachment_cleanup, attachment_digest_matches, attachment_existing_directory,
    attachment_fs_success, attachment_length_matches, attachment_open_descriptor,
    attachment_open_flags, attachment_publication, attachment_regular, attachment_size_complete,
    attachment_stage_attempt, attachment_staging_range, attachment_staging_suffix, AttachmentChunk,
    AttachmentDirectory, AttachmentPublication, AttachmentStagingAttempt,
    ATTACHMENT_RECORD as RECORD,
};
use cma_runtime::enforcement::exact_bytes;
use cma_runtime_wire::agent_attachment::{AgentAttachmentReceipt, AgentAttachmentRequest};
use sha2::{Digest as _, Sha256};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};

// formal: core — Read mountinfo only for the checked configured Home and identity, then require a mounted Home row. | attachment_publication_plan::attachment_home_config
pub(crate) fn supported(config: &RuntimeConfig) -> bool {
    let mut components = config.home.components();
    let parts = std::array::from_fn(|_| components.next().map(|part| part.as_os_str().as_bytes()));
    attachment_home_config(parts, &config.home_identity)
        && std::fs::read_to_string("/proc/self/mountinfo").is_ok_and(|text| mounted_home(&text))
}

fn mounted_home(mounts: &str) -> bool {
    mounts.lines().any(|line| {
        // proc_pid_mountinfo(5) defines the mount point as the fifth field.
        let mut fields = line.split_whitespace();
        attachment_mount_row(std::array::from_fn(|_| fields.next()))
    })
}

// formal: core — Apply upload admission, replay, ordered staging and verified publication readback. | attachment_publication_plan::attachment_publish_effects
pub(crate) fn publish(
    root: &Path,
    request: &AgentAttachmentRequest,
    content: &[u8],
) -> Result<AgentAttachmentReceipt> {
    attachment_upload_gate(request.validate_content(content)).map_err(rejected)?;
    let home = directory(root)?;
    let [namespace, agent] = attachment_destination(request.agent_id.as_str());
    let attachments = child(&home, namespace)?;
    let agent = child(&attachments, agent)?;
    let identity = manifest(request)?;
    match attachment_replay(existing(&agent, request, &identity)) {
        AttachmentReplay::CreateStage => {}
        AttachmentReplay::Return(receipt) => return Ok(receipt),
        AttachmentReplay::Refuse(error) => return Err(error),
    }
    let stage = Stage::for_transfer(&agent, request)?;
    for (name, bytes) in attachment_stage_files(&request.name, content, &identity) {
        write_new(&stage.directory, name, bytes)?;
    }
    let mut published = Ok(());
    for effect in attachment_publish_effects(&stage.name, &request.attachment_id) {
        match effect {
            AttachmentPublishEffect::SyncStage => stage.directory.sync_all().map_err(io_error)?,
            AttachmentPublishEffect::Rename { from, to } => {
                published = publish_directory(&agent, from, to)
                    .map_err(|error| (error.raw_os_error(), error));
            }
        }
    }
    // renameat2(2) and renameatx_np(2) report occupied destinations without replacing them.
    let mode = match attachment_publication(published, libc::EEXIST, libc::ENOTEMPTY) {
        AttachmentPublication::SyncAndRead => {
            agent.sync_all().map_err(io_error)?;
            AttachmentReadMode::Published
        }
        AttachmentPublication::ReadConcurrent => AttachmentReadMode::Concurrent,
        AttachmentPublication::Refuse(error) => return Err(io_error(error)),
    };
    // Verify the complete named directory even when another transfer published first.
    attachment_readback(mode, existing(&agent, request, &identity)).map_err(|error| match error {
        AttachmentReadError::Missing(detail) => rejected(detail),
        AttachmentReadError::Read(error) => error,
    })
}

// formal: core — Serialize the exact selected replay fields in the existing JSON order. | attachment_publication_plan::attachment_record
fn manifest(request: &AgentAttachmentRequest) -> Result<Vec<u8>> {
    let fields = attachment_record(
        &request.sandbox_id,
        request.agent_id.as_str(),
        &request.attachment_id,
        &request.name,
        &request.media_type,
        request.size_bytes,
        &request.sha256,
    );
    serde_json::to_vec(&serde_json::json!({
        "schema": fields.schema, "sandbox_id": fields.sandbox, "agent_id": fields.agent,
        "attachment_id": fields.attachment, "name": fields.name,
        "media_type": fields.media, "size_bytes": fields.size, "sha256": fields.sha256,
    }))
    .map_err(io_error)
}

// formal: core — Apply the checked replay directory disposition and verify the observed manifest, lengths and digest. | attachment_rules::attachment_existing_directory
fn existing(
    parent: &File,
    request: &AgentAttachmentRequest,
    identity: &[u8],
) -> Result<Option<AgentAttachmentReceipt>> {
    let observed = open_at(
        parent,
        &request.attachment_id,
        libc::O_RDONLY | libc::O_DIRECTORY,
        0,
    )
    .map_err(|error| error.kind() as u32);
    let directory =
        match attachment_existing_directory(observed, std::io::ErrorKind::NotFound as u32) {
            AttachmentDirectory::Open(directory) => directory,
            AttachmentDirectory::Absent => return Ok(None),
            AttachmentDirectory::Refuse => {
                return Err(rejected("attachment identity is not a real directory"))
            }
        };
    let record = regular(&directory, RECORD)?;
    if !attachment_length_matches(
        record.metadata().map_err(io_error)?.len(),
        identity.len() as u64,
    ) {
        return Err(conflict());
    }
    let mut stored = Vec::new();
    record
        .take(4097)
        .read_to_end(&mut stored)
        .map_err(io_error)?;
    if !exact_bytes(&stored, identity) {
        return Err(conflict());
    }
    let mut payload = regular(&directory, &request.name)?;
    if !attachment_length_matches(
        payload.metadata().map_err(io_error)?.len(),
        request.size_bytes,
    ) {
        return Err(conflict());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut remaining = request.size_bytes;
    loop {
        let read = payload.read(&mut buffer).map_err(io_error)?;
        match attachment_chunk(remaining, read as u64) {
            AttachmentChunk::End => break,
            AttachmentChunk::TooLong => return Err(conflict()),
            AttachmentChunk::Read { remaining: unread } => remaining = unread,
        }
        digest.update(&buffer[..read]);
    }
    if !attachment_size_complete(remaining)
        || !attachment_digest_matches(&format!("{:x}", digest.finalize()), &request.sha256)
    {
        return Err(conflict());
    }
    Ok(Some(AgentAttachmentReceipt::for_request(request)))
}

// formal: core — Open the exact Home directory with native no-follow flags and preserve its refusal. | attachment_publication_plan::attachment_open_directory
fn directory(path: &Path) -> Result<File> {
    let flags = attachment_open_flags(libc::O_DIRECTORY, libc::O_NOFOLLOW, libc::O_CLOEXEC);
    let observed = OpenOptions::new().read(true).custom_flags(flags).open(path);
    attachment_open_directory(AttachmentDirectoryRole::Home, observed).map_err(rejected)
}

// formal: core — Apply the native directory creation disposition before opening the named child. | attachment_publication_plan::attachment_mkdir
fn child(parent: &File, name: &str) -> Result<File> {
    let encoded = cstring(name)?;
    // SAFETY: parent is a live directory descriptor and the child name is NUL-terminated.
    let status = unsafe { libc::mkdirat(parent.as_raw_fd(), encoded.as_ptr(), 0o700) };
    let error = std::io::Error::last_os_error();
    match attachment_mkdir(
        i64::from(status),
        error.kind() as u32,
        std::io::ErrorKind::AlreadyExists as u32,
    ) {
        AttachmentMkdir::SyncParent => parent.sync_all().map_err(io_error)?,
        AttachmentMkdir::UseExisting => {}
        AttachmentMkdir::Refuse => return Err(io_error(error)),
    }
    let observed = open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0);
    attachment_open_directory(AttachmentDirectoryRole::Child, observed).map_err(rejected)
}

// formal: core — Apply checked descriptor-relative open flags and the native descriptor result. | attachment_rules::attachment_open_flags
pub(crate) fn open_at(
    parent: &File,
    name: &str,
    flags: i32,
    mode: libc::mode_t,
) -> std::io::Result<File> {
    let name = CString::new(name).map_err(std::io::Error::other)?;
    // openat(2) uses the native no-follow and close-on-exec flag values.
    let flags = attachment_open_flags(flags, libc::O_NOFOLLOW, libc::O_CLOEXEC);
    // SAFETY: all paths are one validated component beneath an owned descriptor.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags,
            libc::c_uint::from(mode),
        )
    };
    match attachment_open_descriptor(fd) {
        None => Err(std::io::Error::last_os_error()),
        Some(fd) => {
            // SAFETY: openat returned a new owned descriptor, transferred exactly once.
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }
}

// formal: core — Check the observed file kind and link count before returning the open descriptor. | attachment_rules::attachment_regular
fn regular(parent: &File, name: &str) -> Result<File> {
    let file =
        open_at(parent, name, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|_| conflict())?;
    let metadata = file.metadata().map_err(io_error)?;
    if !attachment_regular(metadata.is_file(), metadata.nlink()) {
        return Err(conflict());
    }
    Ok(file)
}

// formal: core — Exclusively open the named file and apply the checked write and sync order. | attachment_publication_plan::attachment_file_effects
fn write_new(parent: &File, name: &str, content: &[u8]) -> Result<()> {
    // openat(2) uses O_EXCL with O_CREAT to require a new file.
    let (flags, mode) = attachment_payload_open(libc::O_WRONLY, libc::O_CREAT, libc::O_EXCL);
    let mut file = open_at(parent, name, flags, libc::mode_t::from(mode)).map_err(io_error)?;
    for effect in attachment_file_effects(content) {
        match effect {
            AttachmentWriteEffect::Write(bytes) => file.write_all(bytes).map_err(io_error)?,
            AttachmentWriteEffect::SyncFile => file.sync_all().map_err(io_error)?,
        }
    }
    Ok(())
}

// formal: core — Apply the exclusive rename result and return its native error when refused. | attachment_rules::attachment_fs_success
pub(crate) fn publish_directory(parent: &File, from: &str, to: &str) -> std::io::Result<()> {
    let from = CString::new(from).map_err(std::io::Error::other)?;
    let to = CString::new(to).map_err(std::io::Error::other)?;
    #[cfg(target_os = "linux")]
    // SAFETY: both path components and the directory descriptors remain live.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    // SAFETY: same descriptor/path guarantees; RENAME_EXCL never replaces a target.
    let result = unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    if attachment_fs_success(result.into()) {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

struct Stage {
    parent: File,
    directory: File,
    name: String,
    payload: String,
}
impl Stage {
    // formal: core — Render the checked staging prefix and apply the observed staging attempt disposition. | attachment_rules::attachment_stage_attempt
    fn for_transfer(parent: &File, request: &AgentAttachmentRequest) -> Result<Self> {
        let prefix = attachment_stage_prefix(&request.boot_id, &request.attachment_id).concat();
        for name in staging_names(prefix) {
            let observed = Self::create(parent, name, &request.name)
                .map_err(|error| (error.kind() as u32, error));
            match attachment_stage_attempt(observed, std::io::ErrorKind::AlreadyExists as u32) {
                AttachmentStagingAttempt::Use(stage) => return Ok(stage),
                // A live transfer or an unidentified leftover keeps its inode.
                AttachmentStagingAttempt::Continue => continue,
                AttachmentStagingAttempt::Refuse(error) => return Err(io_error(error)),
            }
        }
        Err(staging_exhausted())
    }

    #[cfg(test)]
    fn new(parent: &File, payload: &str) -> Result<Self> {
        Self::create(parent, ".upload-test-transfer".into(), payload).map_err(io_error)
    }

    // formal: core — Open exactly the stage whose native exclusive creation succeeded. | attachment_publication_plan::attachment_open_stage
    fn create(parent: &File, name: String, payload: &str) -> std::io::Result<Self> {
        let encoded = CString::new(name.as_str()).map_err(std::io::Error::other)?;
        let parent = parent.try_clone()?;
        // SAFETY: validated transfer and boot IDs form one component beneath the
        // retained directory. Exclusive creation rejects a concurrent writer.
        let status = unsafe { libc::mkdirat(parent.as_raw_fd(), encoded.as_ptr(), 0o700) };
        let observed_name = attachment_open_stage(i64::from(status), &name)
            .ok_or_else(std::io::Error::last_os_error)?;
        Ok(Self {
            directory: open_at(
                &parent,
                observed_name,
                libc::O_RDONLY | libc::O_DIRECTORY,
                0,
            )?,
            parent,
            name,
            payload: payload.to_owned(),
        })
    }
}

static NEXT_STAGING_RANGE: AtomicUsize = AtomicUsize::new(STAGING_PROBES);

// formal: core — Apply the exact staging range to the atomic reservation and render the resulting names. | attachment_rules::attachment_staging_range
pub(crate) fn staging_names(prefix: String) -> impl Iterator<Item = String> {
    // Most attempts find a name in the original range. A full range acquires
    // a fresh suffix interval, so unrelated callers cannot reset a retry.
    let continuation = std::iter::once_with(|| {
        let start = NEXT_STAGING_RANGE
            .fetch_update(
                Ordering::Relaxed,
                Ordering::Relaxed,
                attachment_staging_range,
            )
            .ok()?;
        attachment_staging_range(start).map(|end| start..end)
    })
    .flatten()
    .flatten();
    (0..STAGING_PROBES)
        .chain(continuation)
        .map(move |attempt| staging_name(&prefix, attempt))
}

#[cfg(test)]
pub(crate) fn held_staging_probe() -> (
    std::sync::MutexGuard<'static, ()>,
    impl Iterator<Item = usize>,
) {
    static EXHAUSTION_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = EXHAUSTION_TEST.lock().unwrap();
    let start = NEXT_STAGING_RANGE.load(Ordering::Relaxed);
    (
        guard,
        (0..STAGING_PROBES).chain(start..start + STAGING_PROBES),
    )
}

pub(crate) fn staging_exhausted() -> RuntimeError {
    RuntimeError::unavailable(
        "staging_names_occupied",
        "the current staging name search range is occupied; retry the operation",
    )
}

// formal: core — Render the prefix and the selected optional decimal suffix. | attachment_rules::attachment_staging_suffix
pub(crate) fn staging_name(prefix: &str, attempt: usize) -> String {
    match attachment_staging_suffix(attempt) {
        None => prefix.to_owned(),
        Some(suffix) => format!("{prefix}-{suffix}"),
    }
}
impl Drop for Stage {
    // formal: core — Apply the selected cleanup to the named staging inode and its ordered children. | attachment_rules::attachment_cleanup
    fn drop(&mut self) {
        // Published staging names are gone. Never remove through the destination
        // descriptor: it now contains the owner's committed upload.
        let Ok(named) = open_at(
            &self.parent,
            &self.name,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        ) else {
            return;
        };
        let Ok(named) = named.metadata() else {
            return;
        };
        let Ok(owned) = self.directory.metadata() else {
            return;
        };
        let Some(files) = attachment_cleanup(
            (named.dev(), named.ino()),
            (owned.dev(), owned.ino()),
            &self.payload,
        ) else {
            return;
        };
        for file in files {
            if let Ok(file) = CString::new(file.as_bytes()) {
                // SAFETY: unlinkat removes only this stage's named directory entry.
                unsafe {
                    libc::unlinkat(self.directory.as_raw_fd(), file.as_ptr(), 0);
                }
            }
        }
        if let Ok(name) = CString::new(self.name.as_bytes()) {
            // SAFETY: removes only the now-empty, unpublished temporary directory.
            unsafe {
                libc::unlinkat(self.parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR);
            }
        }
    }
}
fn cstring(value: &str) -> Result<CString> {
    CString::new(value).map_err(io_error)
}
fn rejected(detail: &str) -> RuntimeError {
    RuntimeError::rejected("attachment_upload_refused", detail)
}
fn conflict() -> RuntimeError {
    RuntimeError::rejected(
        "attachment_upload_conflict",
        "attachment ID already names different or modified content",
    )
}
fn io_error(error: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::unavailable(
        "attachment_upload_io",
        format!("attachment storage failed: {error}"),
    )
}

#[cfg(test)]
#[path = "agent_attachment_tests.rs"]
mod tests;

#[cfg(test)]
#[test]
fn equal_upload_skips_live_and_abandoned_stages_then_replays_the_published_receipt() {
    let root = std::env::temp_dir().join(format!("cma-upload-collision-{}", uuid::Uuid::new_v4()));
    let bytes = b"complete upload";
    let request = AgentAttachmentRequest {
        sandbox_id: "sbx_fixture".into(),
        runtime_generation: 1,
        boot_id: "a".repeat(32),
        agent_id: cma_runtime_wire::agent::AgentSlot::new("agt_fixture"),
        attachment_id: format!("att_{}", "b".repeat(64)),
        name: "upload.txt".into(),
        media_type: "text/plain".into(),
        size_bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    };
    let directory_path = root.join("attachments").join(request.agent_id.as_str());
    std::fs::create_dir_all(&directory_path).unwrap();
    let directory = directory(&directory_path).unwrap();
    let prefix = format!(".upload-{}-{}", request.boot_id, request.attachment_id);
    let live = Stage::create(&directory, prefix.clone(), &request.name).unwrap();
    write_new(&live.directory, &request.name, b"in flight").unwrap();
    let abandoned = directory_path.join(format!("{prefix}-1"));
    std::fs::create_dir(&abandoned).unwrap();
    std::fs::write(abandoned.join(&request.name), b"unknown partial").unwrap();

    let (_probe_guard, probe) = held_staging_probe();
    for attempt in probe.filter(|attempt| *attempt >= 2) {
        std::fs::create_dir(directory_path.join(staging_name(&prefix, attempt))).unwrap();
    }
    let error = publish(&root, &request, bytes).unwrap_err();
    assert!(error.retryable);
    assert!(!directory_path.join(&request.attachment_id).exists());
    let receipt = publish(&root, &request, bytes).unwrap();
    assert_eq!(publish(&root, &request, bytes).unwrap(), receipt);
    assert_eq!(
        std::fs::read(directory_path.join(prefix).join(&request.name)).unwrap(),
        b"in flight"
    );
    assert_eq!(
        std::fs::read(abandoned.join(&request.name)).unwrap(),
        b"unknown partial"
    );
    assert_eq!(
        std::fs::read(
            directory_path
                .join(&request.attachment_id)
                .join(&request.name)
        )
        .unwrap(),
        bytes
    );
    drop(live);
    std::fs::remove_dir_all(root).unwrap();
}
