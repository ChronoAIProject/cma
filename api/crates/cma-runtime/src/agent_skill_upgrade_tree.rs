//! Compare paths, entry types and bytes; remount policy and umask are not content identity.
use super::{
    conflict, io,
    preparation::{DirectoryIdentity, Stage},
    MARKER,
};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{file_fault, rename_new_at},
    config::RuntimeConfig,
    failure::Result,
};
use cma_runtime::skill_custody::{
    held_directory, missing_entry, receipt_file, receipt_read, same_device,
};
use cma_runtime::skill_destination::{
    archive_flags, commit_status, held_child, marker_expected, open_directory, stage_absent,
};
use cma_runtime::skill_limits::{
    archive_mode, archive_source, copy_fallback, digest_chunk, digest_progress, linked_content,
    snapshot_bytes, snapshot_entry, snapshot_kind,
};
use cma_runtime::skill_publication::{
    archive_member, comparison_path, file_unchanged, published_receipt, retain_extras, root_marker,
};
use cma_runtime_wire::agent::AgentSkill;
use cma_runtime_wire::agent_skill_install::AgentSkillInstallReceipt;
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    ffi::CString,
    fs::{File, OpenOptions},
    io::{self as std_io, Read as _},
    os::{
        fd::AsRawFd as _,
        unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    },
    path::Path,
};

pub(crate) fn directory(path: &Path) -> Result<File> {
    // Open every ancestor separately so even an intermediate symlink is refused.
    let mut current = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open("/")
        .map_err(io)?;
    for part in path.components() {
        match part {
            std::path::Component::RootDir => {}
            std::path::Component::Normal(name) => {
                let name = name
                    .to_str()
                    .ok_or_else(|| conflict("non-UTF8 skill path"))?;
                current = fd::open_at(&current, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
                    .map_err(|_| conflict("skill parent is not a real directory"))?;
            }
            _ => return Err(conflict("noncanonical skill parent")),
        }
    }
    Ok(current)
}

// formal: no decision — Borrow every wire identity coordinate in declaration order.
fn receipt_fields(receipt: &AgentSkillInstallReceipt) -> (&str, &str, &str, &str, &str) {
    (
        &receipt.operation_id,
        &receipt.request_sha256,
        receipt.agent_id.as_str(),
        &receipt.skill_id,
        &receipt.archive_sha256,
    )
}

// formal: core — Preserve an absent marker and compare each observed field with its expected counterpart. | skill_publication::published_receipt
pub(crate) fn matches_receipt(
    observed: Option<&AgentSkillInstallReceipt>,
    expected: &AgentSkillInstallReceipt,
) -> bool {
    published_receipt(observed.map(receipt_fields), receipt_fields(expected))
}

#[cfg(test)]
pub(super) fn receipt_matches(path: &Path, expected: &AgentSkillInstallReceipt) -> Result<bool> {
    let directory = directory(path)?;
    Ok(read_receipt(&directory)?.as_ref() == Some(expected))
}

// formal: core — Read one receipt through a held descriptor and decode it after both size checks. | skill_custody::receipt_file
pub(crate) fn read_receipt(directory: &File) -> Result<Option<AgentSkillInstallReceipt>> {
    let file = match crate::agent_attachment::open_at(
        directory,
        MARKER,
        libc::O_RDONLY | libc::O_NONBLOCK,
        0,
    ) {
        Ok(file) => file,
        Err(error) if stage_absent(file_fault(&error)) => return Ok(None),
        Err(_) => return Err(conflict("invalid installation receipt")),
    };
    let metadata = file.metadata().map_err(io)?;
    if !receipt_file(metadata.is_file(), metadata.nlink(), metadata.len()) {
        return Err(conflict("invalid installation receipt"));
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).map_err(io)?;
    if !receipt_read(bytes.len()) {
        return Err(conflict("invalid installation receipt"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| conflict("invalid installation receipt"))
}

// formal: core — Read both descriptors and refuse any change of device or inode. | skill_custody::held_directory
pub(crate) fn require_directory(current: &File, expected: &File) -> Result<()> {
    let DirectoryIdentity(current_device, current_inode) = DirectoryIdentity::from_file(current)?;
    let DirectoryIdentity(held_device, held_inode) = DirectoryIdentity::from_file(expected)?;
    if !held_directory((current_device, current_inode), (held_device, held_inode)) {
        return Err(conflict("skill directory custody changed"));
    }
    Ok(())
}

// formal: core — Open the named child and check both descriptor identities. | skill_custody::held_directory
pub(crate) fn require_child(parent: &File, name: &str, expected: &File) -> Result<()> {
    require_directory(&child_directory(parent, name)?, expected)
}
pub(super) struct Tree {
    entries: BTreeMap<String, Option<String>>,
    pub(super) bytes: u64,
    pub(super) has_extra: bool,
}
impl Tree {
    pub(super) fn digest(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&self.entries).expect("tree entries"))
        )
    }
}
// formal: core — Look up each archive entry in the live snapshot before deciding whether any extra entries require retention. | skill_publication::archive_member
pub(super) fn prove_previous(
    expected: &File,
    target: &File,
    receipt: Option<&AgentSkillInstallReceipt>,
) -> Result<(Tree, String)> {
    let expected = snapshot_open(expected, None)?;
    let mut actual = snapshot_open(target, receipt)?;
    if expected
        .entries
        .iter()
        .any(|(path, value)| {
            !archive_member(
                actual.entries.get(path).map(|entry| entry.as_deref()),
                value.as_deref(),
            )
        })
    {
        return Err(crate::failure::RuntimeError::rejected(
            "agent_skill_upgrade_modified",
            "Archive-owned files changed or are missing; save your edits outside the skill directory and restore the installed version before retrying.",
        ));
    }
    // Additional regular content (including runtime caches) is retained in the
    // exchanged old tree outside discovery, never deleted or copied into the new version.
    actual.has_extra = retain_extras(actual.entries.len(), expected.entries.len());
    Ok((actual, expected.digest()))
}

// formal: core — Apply the existing tree size and identity checks before digesting. | skill_limits::snapshot_bytes
pub(super) fn digest_open(
    directory: &File,
    receipt: Option<&AgentSkillInstallReceipt>,
) -> Result<String> {
    Ok(snapshot_open(directory, receipt)?.digest())
}

// formal: core — Initialize the counters and traverse one held tree under the comparison limits. | skill_limits::snapshot_entry
fn snapshot_open(directory: &File, receipt: Option<&AgentSkillInstallReceipt>) -> Result<Tree> {
    let mut tree = BTreeMap::new();
    let mut entries = 0usize;
    let mut bytes = 0u64;
    walk(directory, "", receipt, &mut tree, &mut entries, &mut bytes)?;
    Ok(Tree {
        entries: tree,
        bytes,
        has_extra: false,
    })
}

pub(crate) async fn install_staged_archive(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    skill: &AgentSkill,
    reservation: &Stage,
    entry: &str,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<File> {
    let staged = reservation.open()?;
    let private = directory(&config.state_root)?;
    // The shared extractor uses paths. Receive the archive in private runtime
    // state outside the Agent Home, then transfer it through held descriptors.
    let scratch_name = reservation.extraction_name();
    let scratch = reservation.create_private_entry(&private, &scratch_name, "extract")?;
    let result = async {
        let scratch_path = config.state_root.join(&scratch_name);
        crate::skills::install_prepared(config, client, skill, &scratch_path.join("archive"))
            .await?;
        check()?;
        reservation.require_current()?;
        require_directory(&directory(&config.state_root)?, &private)?;
        require_child(&private, &scratch_name, &scratch)?;
        let archive = child_directory(&scratch, "archive")?;
        // Only a same-filesystem rename can publish this inode on Home.
        // A cross-filesystem copy records the destination inode at allocation.
        if same_device(
            archive.metadata().map_err(io)?.dev(),
            staged.metadata().map_err(io)?.dev(),
        ) {
            reservation.remember_entry(entry, &archive)?;
        }
        let candidate = match rename_new_at(
            scratch.as_raw_fd(),
            Path::new("archive"),
            staged.as_raw_fd(),
            Path::new(entry),
        ) {
            Ok(()) => archive,
            Err(error) if copy_fallback(error.raw_os_error(), libc::EXDEV) => {
                reservation.forget_entry(entry)?;
                let (private_home, copy_name) = reservation.copy_location(entry);
                let destination =
                    reservation.create_private_entry(private_home, &copy_name, entry)?;
                copy_archive(&archive, &destination)?;
                reservation.require_current()?;
                require_child(private_home, &copy_name, &destination)?;
                rename_new_at(
                    private_home.as_raw_fd(),
                    Path::new(&copy_name),
                    staged.as_raw_fd(),
                    Path::new(entry),
                )
                .map_err(io)?;
                private_home.sync_all().map_err(io)?;
                destination
            }
            Err(error) => return Err(io(error)),
        };
        staged.sync_all().map_err(io)?;
        reservation.require_current()?;
        require_child(&staged, entry, &candidate)?;
        Ok(candidate)
    }
    .await;
    if let Err(error) = reservation.clean_extraction() {
        tracing::warn!(code = %error.code, "private skill extraction cleanup failed");
    }
    result
}

// formal: core — Open the new child only after successful exclusive mkdirat. | skill_destination::commit_status
fn create_directory(parent: &File, name: &str) -> Result<File> {
    let component = CString::new(name)
        .map_err(std_io::Error::other)
        .map_err(io)?;
    // SAFETY: the pathname is a single component beneath the held parent.
    let status = unsafe { libc::mkdirat(parent.as_raw_fd(), component.as_ptr(), 0o700) };
    if !commit_status(i64::from(status)) {
        return Err(io(std_io::Error::last_os_error()));
    }
    child_directory(parent, name)
}

// formal: core — Recurse on directories and copy validated regular files with only the checked permission bits. | skill_limits::archive_source
fn copy_archive(source: &File, destination: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    for name in fd::names(source)? {
        if let Some(subdirectory) = open_entry(source, &name)? {
            copy_archive(&subdirectory, &create_directory(destination, &name)?)?;
        } else {
            let mut input = fd::open_at(source, &name, libc::O_RDONLY, 0)?;
            let metadata = input.metadata().map_err(io)?;
            if !archive_source(metadata.is_file(), metadata.nlink()) {
                return Err(conflict(
                    "private skill archive contains an unexpected entry",
                ));
            }
            let mut output = fd::open_at(
                destination,
                &name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                0o600,
            )?;
            std_io::copy(&mut input, &mut output).map_err(io)?;
            output
                .set_permissions(std::fs::Permissions::from_mode(archive_mode(metadata.mode())))
                .map_err(io)?;
            output.sync_all().map_err(io)?;
        }
    }
    destination
        .set_permissions(source.metadata().map_err(io)?.permissions())
        .map_err(io)?;
    destination.sync_all().map_err(io)
}
// formal: core — Check the root marker, each opened inode, and the bounds before reading content. | skill_destination::held_child
fn walk(
    directory: &File,
    prefix: &str,
    receipt: Option<&AgentSkillInstallReceipt>,
    tree: &mut BTreeMap<String, Option<String>>,
    entries: &mut usize,
    bytes: &mut u64,
) -> Result<()> {
    if !comparison_path(prefix.len(), prefix.bytes().filter(|b| *b == b'/').count()) {
        return Err(conflict("skill tree exceeds comparison bounds"));
    }
    let mut names = fd::names(directory).map_err(|_| conflict("unreadable skill directory"))?;
    names.sort();
    let marker = receipt.and_then(|_| {
        names
            .iter()
            .find(|name| root_marker(prefix.len(), name, MARKER))
    });
    if !marker_expected(receipt.map(|_| ()), marker.map(String::as_str)) {
        return Err(conflict("previous installation receipt is absent"));
    }
    for name in names {
        if root_marker(prefix.len(), &name, MARKER) {
            let expected = receipt.ok_or_else(|| conflict("unexpected installation receipt"))?;
            let data = fd::read_regular(directory, &name, 4096)
                .map_err(|_| conflict("invalid installation receipt"))?;
            let observed = serde_json::from_slice::<AgentSkillInstallReceipt>(&data).ok();
            if !matches_receipt(observed.as_ref(), expected) {
                return Err(conflict(
                    "installation receipt does not match the expected version",
                ));
            }
            continue;
        }
        *entries = snapshot_entry(*entries)
            .ok_or_else(|| conflict("skill tree exceeds comparison bounds"))?;
        let metadata =
            fd::stat(directory, &name).map_err(|_| conflict("unreadable skill entry"))?;
        let is_directory = snapshot_kind(
            metadata.st_mode as u32,
            libc::S_IFMT as u32,
            libc::S_IFDIR as u32,
            libc::S_IFREG as u32,
        )
        .ok_or_else(|| conflict("skill contains a symlink or special entry"))?;
        let mut file = fd::open_at(
            directory,
            &name,
            archive_flags(is_directory, libc::O_RDONLY, libc::O_DIRECTORY),
            0,
        )
        .map_err(|_| conflict("skill entry changed during comparison"))?;
        let before = file.metadata().map_err(io)?;
        #[cfg(target_os = "macos")]
        let device = metadata.st_dev as u64;
        #[cfg(not(target_os = "macos"))]
        let device = metadata.st_dev;
        if !held_child((device, metadata.st_ino), (before.dev(), before.ino())) {
            return Err(conflict("skill entry changed during comparison"));
        }
        let relative = format!("{prefix}{name}");
        if is_directory {
            tree.insert(relative.clone(), None);
            walk(&file, &(relative + "/"), None, tree, entries, bytes)?;
        } else {
            if !linked_content(before.nlink()) {
                return Err(conflict("skill contains a hard linked file"));
            }
            *bytes = snapshot_bytes(*bytes, before.len())
                .ok_or_else(|| conflict("skill tree too large"))?;
            let mut hash = Sha256::new();
            hash.update(before.len().to_be_bytes());
            let mut remaining = before.len();
            let mut buffer = vec![0u8; digest_chunk(remaining)];
            while remaining > 0 {
                let count = file
                    .read(&mut buffer[..digest_chunk(remaining)])
                    .map_err(io)?;
                remaining = digest_progress(remaining, count)
                    .ok_or_else(|| conflict("skill file changed during comparison"))?;
                hash.update(&buffer[..count]);
            }
            tree.insert(relative, Some(format!("{:x}", hash.finalize())));
            let after = file.metadata().map_err(io)?;
            if !file_unchanged(
                (before.len(), before.mtime(), before.mtime_nsec(), before.ctime(), before.ctime_nsec()),
                (after.len(), after.mtime(), after.mtime_nsec(), after.ctime(), after.ctime_nsec()),
            ) {
                return Err(conflict("skill file changed during comparison"));
            }
        }
    }
    Ok(())
}

// formal: no decision — Open the named child with the directory-only flag beneath the held parent.
pub(super) fn child_directory(parent: &File, name: &str) -> Result<File> {
    fd::open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
}

// formal: core — Confirm both held descriptors again under their exchanged names. | skill_custody::held_directory
pub(super) fn exchange(
    parent: &File,
    staged: &File,
    target: &str,
    installed: &File,
    candidate: &File,
) -> Result<()> {
    require_child(staged, "new", candidate)?;
    require_child(parent, target, installed)?;
    let name = CString::new(target).map_err(|_| conflict("invalid skill id"))?;
    exchange_entries(staged, c"new", parent, &name).map_err(io)?;
    require_child(staged, "new", installed)?;
    require_child(parent, target, candidate)
}

// formal: core — Preserve swap flags and report nonzero syscall results immediately. | skill_destination::commit_status
pub(crate) fn exchange_entries(
    source_parent: &File,
    source: &std::ffi::CStr,
    target_parent: &File,
    target: &std::ffi::CStr,
) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    // SAFETY: the caller supplies two live directory descriptors and names.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            source_parent.as_raw_fd(),
            source.as_ptr(),
            target_parent.as_raw_fd(),
            target.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    #[cfg(target_os = "macos")]
    // SAFETY: the caller supplies two live directory descriptors and names.
    let result = unsafe {
        libc::renameatx_np(
            source_parent.as_raw_fd(),
            source.as_ptr(),
            target_parent.as_raw_fd(),
            target.as_ptr(),
            libc::RENAME_SWAP,
        )
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let result = -1;
    if !commit_status(result as i64) {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// formal: core — Mask the observed type before opening and preserve every error except a missing entry. | skill_destination::open_directory
pub(super) fn open_entry(parent: &File, name: &str) -> Result<Option<File>> {
    match fd::stat(parent, name) {
        Ok(stat) if open_directory(
            stat.st_mode as u32,
            libc::S_IFMT as u32,
            libc::S_IFDIR as u32,
        ) => {
            fd::open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0).map(Some)
        }
        Ok(_) => Ok(None),
        Err(error) if missing_entry(&error.code) => Ok(None),
        Err(error) => Err(error),
    }
}
