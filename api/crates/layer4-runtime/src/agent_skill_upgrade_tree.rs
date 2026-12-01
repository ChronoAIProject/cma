//! Compare paths, entry types and bytes; remount policy and umask are not content identity.
use super::{
    conflict, io,
    preparation::{DirectoryIdentity, Stage},
    MARKER,
};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{io_error, rejected, rename_new_at},
    config::RuntimeConfig,
    failure::Result,
};
use layer3_adapter::{AgentSkill, AgentSkillInstallReceipt};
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

pub(super) fn directory(path: &Path) -> Result<File> {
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

pub(super) fn receipt_matches(path: &Path, expected: &AgentSkillInstallReceipt) -> Result<bool> {
    let directory = directory(path)?;
    match fd::stat(&directory, MARKER) {
        Ok(_) => {
            let bytes = fd::read_regular(&directory, MARKER, 4096)
                .map_err(|_| conflict("invalid installation receipt"))?;
            Ok(serde_json::from_slice::<AgentSkillInstallReceipt>(&bytes)
                .ok()
                .as_ref()
                == Some(expected))
        }
        Err(_) => Ok(false),
    }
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
pub(super) fn prove_previous(
    expected: &Path,
    target: &Path,
    receipt: Option<&AgentSkillInstallReceipt>,
) -> Result<Tree> {
    let expected = snapshot(expected, None)?;
    let mut actual = snapshot(target, receipt)?;
    if expected
        .entries
        .iter()
        .any(|(path, value)| actual.entries.get(path) != Some(value))
    {
        return Err(crate::failure::RuntimeError::rejected(
            "agent_skill_upgrade_modified",
            "Archive-owned files changed or are missing; save your edits outside the skill directory and restore the installed version before retrying.",
        ));
    }
    // Additional regular content (including runtime caches) is retained in the
    // exchanged old tree outside discovery, never deleted or copied into the new version.
    actual.has_extra = actual.entries.len() != expected.entries.len();
    Ok(actual)
}
pub(super) fn digest(path: &Path, receipt: Option<&AgentSkillInstallReceipt>) -> Result<String> {
    Ok(snapshot(path, receipt)?.digest())
}

pub(super) fn digest_open(
    directory: &File,
    receipt: Option<&AgentSkillInstallReceipt>,
) -> Result<String> {
    Ok(snapshot_open(directory, receipt)?.digest())
}

fn snapshot(path: &Path, receipt: Option<&AgentSkillInstallReceipt>) -> Result<Tree> {
    let directory = directory(path)?;
    snapshot_open(&directory, receipt)
}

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
    let private = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&config.state_root)
        .map_err(io)?;
    // The shared extractor uses paths. Receive the archive in private runtime
    // state outside the Agent Home, then transfer it through held descriptors.
    let scratch_name = reservation.extraction_name();
    let scratch_path = config.state_root.join(&scratch_name);
    let scratch = create_directory(&private, &scratch_name)?;
    let result = async {
        crate::skills::install_prepared(config, client, skill, &scratch_path.join("archive"))
            .await?;
        check()?;
        reservation.require_current()?;
        let archive = child_directory(&scratch, "archive")?;
        match rename_new_at(
            scratch.as_raw_fd(),
            Path::new("archive"),
            staged.as_raw_fd(),
            Path::new(entry),
        ) {
            Ok(()) => {}
            Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
                let destination = create_directory(&staged, entry)?;
                copy_archive(&archive, &destination)?;
            }
            Err(error) => return Err(io(error)),
        }
        staged.sync_all().map_err(io)?;
        child_directory(&staged, entry)
    }
    .await;
    if let Err(error) = remove_tree(&private, &scratch_name, &scratch, 0) {
        tracing::warn!(code = %error.code, "private skill extraction cleanup failed");
    }
    result
}

fn create_directory(parent: &File, name: &str) -> Result<File> {
    let component = CString::new(name)
        .map_err(std_io::Error::other)
        .map_err(io)?;
    // SAFETY: the pathname is a single component beneath the held parent.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), component.as_ptr(), 0o700) } != 0 {
        return Err(io(std_io::Error::last_os_error()));
    }
    child_directory(parent, name)
}

fn copy_archive(source: &File, destination: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    for name in fd::names(source)? {
        if let Some(subdirectory) = open_entry(source, &name)? {
            copy_archive(&subdirectory, &create_directory(destination, &name)?)?;
        } else {
            let mut input = fd::open_at(source, &name, libc::O_RDONLY, 0)?;
            let metadata = input.metadata().map_err(io)?;
            if !metadata.is_file() || metadata.nlink() != 1 {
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
                .set_permissions(std::fs::Permissions::from_mode(metadata.mode() & 0o777))
                .map_err(io)?;
            output.sync_all().map_err(io)?;
        }
    }
    destination
        .set_permissions(source.metadata().map_err(io)?.permissions())
        .map_err(io)?;
    destination.sync_all().map_err(io)
}
fn walk(
    directory: &File,
    prefix: &str,
    receipt: Option<&AgentSkillInstallReceipt>,
    tree: &mut BTreeMap<String, Option<String>>,
    entries: &mut usize,
    bytes: &mut u64,
) -> Result<()> {
    if prefix.len() > 4096 || prefix.bytes().filter(|b| *b == b'/').count() > 64 {
        return Err(conflict("skill tree exceeds comparison bounds"));
    }
    let mut names = fd::names(directory).map_err(|_| conflict("unreadable skill directory"))?;
    names.sort();
    if prefix.is_empty() && receipt.is_some() && !names.iter().any(|name| name == MARKER) {
        return Err(conflict("previous installation receipt is absent"));
    }
    for name in names {
        if prefix.is_empty() && name == MARKER {
            let expected = receipt.ok_or_else(|| conflict("unexpected installation receipt"))?;
            let data = fd::read_regular(directory, &name, 4096)
                .map_err(|_| conflict("invalid installation receipt"))?;
            if serde_json::from_slice::<AgentSkillInstallReceipt>(&data)
                .ok()
                .as_ref()
                != Some(expected)
            {
                return Err(conflict(
                    "installation receipt does not match the expected version",
                ));
            }
            continue;
        }
        *entries += 1;
        if *entries > 8192 {
            return Err(conflict("skill tree exceeds comparison bounds"));
        }
        let metadata =
            fd::stat(directory, &name).map_err(|_| conflict("unreadable skill entry"))?;
        let kind = metadata.st_mode & libc::S_IFMT;
        if !matches!(kind, libc::S_IFREG | libc::S_IFDIR) {
            return Err(conflict("skill contains a symlink or special entry"));
        }
        let mut file = fd::open_at(
            directory,
            &name,
            libc::O_RDONLY
                | if kind == libc::S_IFDIR {
                    libc::O_DIRECTORY
                } else {
                    0
                },
            0,
        )
        .map_err(|_| conflict("skill entry changed during comparison"))?;
        let before = file.metadata().map_err(io)?;
        #[cfg(target_os = "macos")]
        let device = metadata.st_dev as u64;
        #[cfg(not(target_os = "macos"))]
        let device = metadata.st_dev;
        if before.ino() != metadata.st_ino || before.dev() != device {
            return Err(conflict("skill entry changed during comparison"));
        }
        let relative = format!("{prefix}{name}");
        if kind == libc::S_IFDIR {
            tree.insert(relative.clone(), None);
            walk(&file, &(relative + "/"), None, tree, entries, bytes)?;
        } else {
            if before.nlink() != 1 {
                return Err(conflict("skill contains a hard linked file"));
            }
            *bytes = bytes
                .checked_add(before.len())
                .ok_or_else(|| conflict("skill tree too large"))?;
            if *bytes > 256 * 1024 * 1024 {
                return Err(conflict("skill tree too large"));
            }
            let mut hash = Sha256::new();
            hash.update(before.len().to_be_bytes());
            let mut remaining = before.len();
            let mut buffer = vec![0u8; 65536];
            while remaining > 0 {
                let count = file
                    .read(&mut buffer[..remaining.min(65536) as usize])
                    .map_err(io)?;
                if count == 0 {
                    return Err(conflict("skill file changed during comparison"));
                }
                remaining -= count as u64;
                hash.update(&buffer[..count]);
            }
            tree.insert(relative, Some(format!("{:x}", hash.finalize())));
            let after = file.metadata().map_err(io)?;
            if before.len() != after.len()
                || before.mtime() != after.mtime()
                || before.mtime_nsec() != after.mtime_nsec()
                || before.ctime() != after.ctime()
                || before.ctime_nsec() != after.ctime_nsec()
            {
                return Err(conflict("skill file changed during comparison"));
            }
        }
    }
    Ok(())
}

pub(super) fn child_directory(parent: &File, name: &str) -> Result<File> {
    fd::open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
}

pub(super) fn exchange(
    parent: &File,
    staged: &File,
    target: &str,
    installed: &File,
    candidate: &File,
) -> Result<()> {
    for (directory, name, expected) in [(staged, "new", candidate), (parent, target, installed)] {
        if DirectoryIdentity::from_file(&child_directory(directory, name)?)?
            != DirectoryIdentity::from_file(expected)?
        {
            return Err(conflict("skill exchange entry changed"));
        }
    }
    let target = CString::new(target).map_err(|_| conflict("invalid skill id"))?;
    exchange_entries(staged, c"new", parent, &target).map_err(io)
}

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
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn open_entry(parent: &File, name: &str) -> Result<Option<File>> {
    match fd::stat(parent, name) {
        Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFDIR => {
            fd::open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0).map(Some)
        }
        Ok(_) => Ok(None),
        Err(error) if error.code == "file_not_found" => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn isolate(
    from: &File,
    name: &str,
    to: &File,
    isolated: &str,
    expected: DirectoryIdentity,
) -> Result<()> {
    let Some(directory) = open_entry(from, name)? else {
        return Ok(());
    };
    if DirectoryIdentity::from_file(&directory)? != expected {
        return Ok(());
    }
    let rename = |from: &File, source: &str, to: &File, destination: &str| {
        rename_new_at(
            from.as_raw_fd(),
            Path::new(source),
            to.as_raw_fd(),
            Path::new(destination),
        )
        .map_err(io_error)
    };
    rename(from, name, to, isolated)?;
    let observed = open_entry(to, isolated)?;
    if observed
        .as_ref()
        .map(DirectoryIdentity::from_file)
        .transpose()?
        != Some(expected)
    {
        rename(to, isolated, from, name)?;
        return Err(rejected("skill cleanup entry changed before isolation"));
    }
    from.sync_all().map_err(io_error)?;
    to.sync_all().map_err(io_error)
}

pub(super) fn reclaim(parent: &File, name: &str, expected: DirectoryIdentity) -> Result<()> {
    if let Some(directory) = open_entry(parent, name)? {
        if DirectoryIdentity::from_file(&directory)? != expected {
            return Err(rejected("skill cleanup isolation is occupied"));
        }
        remove_tree(parent, name, &directory, 0)?;
    }
    Ok(())
}

pub(super) fn remove_tree(parent: &File, name: &str, directory: &File, depth: usize) -> Result<()> {
    if depth >= 128 {
        return Err(rejected("skill cleanup exceeded directory depth"));
    }
    let Some(named) = open_entry(parent, name)? else {
        return Err(rejected("isolated skill directory disappeared"));
    };
    if DirectoryIdentity::from_file(&named)? != DirectoryIdentity::from_file(directory)? {
        return Err(rejected("isolated skill directory changed"));
    }
    for child in fd::names(&named)? {
        if let Some(subdirectory) = open_entry(&named, &child)? {
            remove_tree(&named, &child, &subdirectory, depth + 1)?;
        } else {
            unlink(&named, &child, 0)?;
        }
    }
    unlink(parent, name, libc::AT_REMOVEDIR)?;
    parent.sync_all().map_err(io_error)
}

pub(super) fn unlink(parent: &File, name: &str, flags: i32) -> Result<()> {
    let name = std::ffi::CString::new(name)
        .map_err(std_io::Error::other)
        .map_err(io_error)?;
    // SAFETY: unlinkat addresses one entry under the retained descriptor and never follows links.
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } == 0 {
        Ok(())
    } else {
        Err(io_error(std_io::Error::last_os_error()))
    }
}
