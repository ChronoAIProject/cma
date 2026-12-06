use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// Create every missing directory and persist each new parent entry.
pub(crate) fn create_dir_all(path: &Path) -> io::Result<()> {
    create_dir_all_with(path, &mut sync_directory)
}

fn create_dir_all_with(
    path: &Path,
    sync: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut cursor = path;
    while std::fs::symlink_metadata(cursor)
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        missing.push(cursor.to_path_buf());
        cursor = cursor.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "directory has no parent")
        })?;
    }
    std::fs::create_dir_all(path)?;
    for created in missing.iter().rev() {
        sync(parent(created)?)?;
    }
    Ok(())
}

pub(crate) fn create_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)?;
    sync_parent(path)
}

/// Rename an entry and persist removal from its old parent and insertion in its new parent.
pub(crate) fn rename(source: &Path, destination: &Path) -> io::Result<()> {
    std::fs::rename(source, destination)?;
    sync_distinct_parents(source, destination)
}

/// Publish a new name atomically without replacing an existing directory.
pub(crate) fn rename_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
    rename_noreplace_entry(source, destination)?;
    sync_renamed_entry(source, destination)
}

pub(crate) fn rename_noreplace_entry(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let old = CString::new(source.as_os_str().as_bytes())?;
    let new = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: both C strings live through the syscall. The kernel checks that
    // the destination is absent atomically and refuses a cross-device move.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn sync_renamed_entry(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(all(test, target_os = "linux"))]
    if let Some(error) = RENAME_SYNC_ERRORS.lock().unwrap().remove(source) {
        return Err(io::Error::new(
            error,
            "fixture interrupted rename durability",
        ));
    }
    sync_distinct_parents(source, destination)
}

#[cfg(all(test, target_os = "linux"))]
static RENAME_SYNC_ERRORS: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, io::ErrorKind>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn fail_rename_sync_for_test(source: &Path, error: io::ErrorKind) {
    let mut pending = RENAME_SYNC_ERRORS.lock().unwrap();
    assert!(pending.insert(source.to_owned(), error).is_none());
}

/// Device identity alone does not distinguish bind mounts of the same volume.
pub(crate) fn mount_identity(path: &Path) -> io::Result<u64> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let name = CString::new(path.as_os_str().as_bytes())?;
        let mut info = std::mem::MaybeUninit::<libc::statx>::zeroed();
        // SAFETY: the path and output buffer remain live through the syscall.
        let status = unsafe {
            libc::syscall(
                libc::SYS_statx,
                libc::AT_FDCWD,
                name.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_MNT_ID,
                info.as_mut_ptr(),
            )
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
        let info = unsafe { info.assume_init() };
        if info.stx_mask & libc::STATX_MNT_ID == 0 {
            return Err(io::Error::other("filesystem mount identity is unavailable"));
        }
        Ok(info.stx_mnt_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(std::fs::symlink_metadata(path)?.dev())
    }
}

pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)?;
    sync_parent(path)
}

pub(crate) fn remove_dir_all(path: &Path) -> io::Result<()> {
    #[cfg(all(test, target_os = "linux"))]
    if REMOVE_TREE_FAILURES.lock().unwrap().remove(path) {
        return Err(io::Error::other("fixture interrupted directory removal"));
    }
    std::fs::remove_dir_all(path)?;
    sync_parent(path)
}

#[cfg(all(test, target_os = "linux"))]
static REMOVE_TREE_FAILURES: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn fail_remove_tree_for_test(path: &Path) {
    assert!(REMOVE_TREE_FAILURES.lock().unwrap().insert(path.to_owned()));
}

pub(crate) fn remove_dir(path: &Path) -> io::Result<()> {
    std::fs::remove_dir(path)?;
    sync_parent(path)
}

pub(crate) fn hard_link(source: &Path, destination: &Path) -> io::Result<()> {
    std::fs::hard_link(source, destination)?;
    sync_parent(destination)
}

pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let existed = std::fs::symlink_metadata(path).is_ok();
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    if existed {
        Ok(())
    } else {
        sync_parent(path)
    }
}

/// Publish a complete replacement record using an exclusive temporary entry.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::OpenOptionsExt;

    let digest = Sha256::digest(bytes);
    for index in 0..256 {
        let temporary = path.with_file_name(format!(".record-{digest:x}-{index}.tmp"));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        file.write_all(bytes)?;
        file.sync_all()?;
        return rename(&temporary, path);
    }
    Err(io::Error::other("atomic record staging names exhausted"))
}

pub(crate) fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "entry has no parent"))?;
    sync_directory(parent)
}

pub(crate) fn sync_file(path: &Path) -> io::Result<()> {
    sync_file_with(path, &mut File::sync_all)
}

pub(crate) fn sync_file_with(
    path: &Path,
    sync: &mut impl FnMut(&File) -> io::Result<()>,
) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file sync target is not a regular file",
        ));
    }
    sync(&file)
}

pub(crate) fn sync_files_and_dirs(files: &[File], dirs: &[PathBuf]) -> io::Result<()> {
    sync_batch(files, File::sync_all)?;
    sync_batch(dirs, |dir| sync_directory(dir))
}

pub(crate) fn sync_dir_set(dirty: std::collections::BTreeSet<PathBuf>) -> io::Result<()> {
    if dirty.is_empty() {
        return Ok(());
    }
    let dirs: Vec<PathBuf> = dirty.into_iter().collect();
    sync_batch(&dirs, |dir| sync_directory(dir))
}

pub(crate) fn sync_file_and_dirs(file: &File, dirs: &[&Path]) -> io::Result<()> {
    if dirs.is_empty() {
        return file.sync_all();
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .iter()
            .copied()
            .map(|dir| scope.spawn(move || sync_directory(dir)))
            .collect();
        let mut first_err = file.sync_all().err();
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) if first_err.is_none() => first_err = Some(error),
                Ok(Err(_)) => {}
                Err(_) if first_err.is_none() => {
                    first_err = Some(io::Error::other("durability sync worker panicked"));
                }
                Err(_) => {}
            }
        }
        match first_err {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
}

pub(crate) fn collect_tree(
    root: &Path,
    files: &mut Vec<PathBuf>,
    dirs: &mut std::collections::BTreeSet<PathBuf>,
) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(root)?;
    if metadata.is_file() && !metadata.file_type().is_symlink() {
        files.push(root.to_path_buf());
        dirs.insert(parent(root)?.to_path_buf());
        return Ok(());
    }
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tree sync root is not a real directory",
        ));
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() && !kind.is_symlink() {
                pending.push(entry.path());
            } else if kind.is_file() && !kind.is_symlink() {
                files.push(entry.path());
            } else if !kind.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "tree contains an unsupported filesystem entry",
                ));
            }
        }
        dirs.insert(directory);
    }
    dirs.insert(parent(root)?.to_path_buf());
    Ok(())
}

pub(crate) fn sync_batch<T: Sync>(
    items: &[T],
    sync: impl Fn(&T) -> io::Result<()> + Sync,
) -> io::Result<()> {
    if items.len() <= 1 {
        for item in items {
            sync(item)?;
        }
        return Ok(());
    }
    let workers = items.len().min(4);
    let chunk_size = items.len().div_ceil(workers);
    let sync = &sync;
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    for item in chunk {
                        sync(item)?;
                    }
                    Ok::<(), io::Error>(())
                })
            })
            .collect();
        let mut first_err = None;
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) if first_err.is_none() => first_err = Some(error),
                Ok(Err(_)) => {}
                Err(_) if first_err.is_none() => {
                    first_err = Some(io::Error::other("durability sync worker panicked"));
                }
                Err(_) => {}
            }
        }
        match first_err {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
}

/// Persist a complete regular-file/directory tree and its entry in its parent.
pub(crate) fn sync_tree(root: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(root)?;
    if metadata.is_file() && !metadata.file_type().is_symlink() {
        sync_file(root)?;
        return sync_parent(root);
    }
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tree sync root is not a real directory",
        ));
    }
    let mut pending = vec![root.to_path_buf()];
    let mut files = Vec::new();
    let mut directories = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() && !kind.is_symlink() {
                pending.push(entry.path());
            } else if kind.is_file() && !kind.is_symlink() {
                files.push(entry.path());
            } else if !kind.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "tree contains an unsupported filesystem entry",
                ));
            }
        }
        directories.push(directory);
    }
    sync_batch(&files, |file| sync_file(file))?;
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for group in directories.chunk_by(|a, b| a.components().count() == b.components().count()) {
        sync_batch(group, |dir| sync_directory(dir))?;
    }
    sync_parent(root)
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    let directory: File = options.open(path)?;
    if !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory sync target is not a directory",
        ));
    }
    directory.sync_all()
}

/// Persist every ancestor entry, including those left visible by a failed mkdir
/// sync. No nearer ancestor has a durability guarantee, so continue to root.
#[cfg(test)]
pub(crate) fn sync_directory_chain(
    path: &Path,
    sync: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    sync(path)?;
    let mut synced = std::collections::BTreeSet::from([path.canonicalize()?]);
    // Temporary roots can contain aliases (for example the platform temp dir).
    // Persist both the resolved directories and the parents holding each alias.
    let mut pending = vec![std::path::absolute(path)?];
    let mut visited = std::collections::BTreeSet::new();
    while let Some(path) = pending.pop() {
        for ancestor in path.ancestors() {
            if !visited.insert(ancestor.to_path_buf()) {
                continue;
            }
            let resolved = ancestor.canonicalize()?;
            for directory in resolved.ancestors() {
                if synced.insert(directory.to_path_buf()) {
                    sync(directory)?;
                }
            }
            if std::fs::symlink_metadata(ancestor)?
                .file_type()
                .is_symlink()
            {
                let target = std::fs::read_link(ancestor)?;
                pending.push(if target.is_absolute() {
                    target
                } else {
                    parent(ancestor)?.join(target)
                });
            }
        }
    }
    Ok(())
}

fn sync_distinct_parents(left: &Path, right: &Path) -> io::Result<()> {
    let left_parent = parent(left)?;
    let right_parent = parent(right)?;
    if left_parent == right_parent {
        return sync_directory(left_parent);
    }
    std::thread::scope(|scope| {
        let right_task = scope.spawn(|| sync_directory(right_parent));
        let left_result = sync_directory(left_parent);
        let right_result = right_task
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("parent directory sync panicked")));
        left_result.and(right_result)
    })
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "entry has no parent"))
}

#[cfg(test)]
#[path = "fs_durability_tests.rs"]
pub(crate) mod tests;
