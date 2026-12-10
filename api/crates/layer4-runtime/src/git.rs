use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use tokio::io::AsyncReadExt as _;

use crate::failure::{Result, RuntimeError};
use crate::writer_fence::ManagedSpawnPermit;

const GIT_TIMEOUT: Duration = Duration::from_secs(120);
// Clone and worktree addition both materialize the complete current tree.
// Large checkouts can still be writing files after the ordinary Git budget.
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(600);
const OUTPUT_LIMIT: usize = 64 * 1024;

pub(crate) struct GitOutput {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Copy)]
pub(crate) struct GitRunner {
    allow_local_sources: bool,
}

impl GitRunner {
    pub(crate) fn new(allow_local_sources: bool) -> Self {
        Self {
            allow_local_sources,
        }
    }

    pub(crate) async fn checked<I, S>(
        &self,
        cwd: &std::path::Path,
        args: I,
        operation: &'static str,
    ) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.checked_with_timeout(cwd, args, operation, GIT_TIMEOUT)
            .await
    }

    pub(crate) async fn checked_clone<I, S>(
        &self,
        cwd: &std::path::Path,
        args: I,
    ) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.checked_checkout(cwd, args, "clone workspace").await
    }

    pub(crate) async fn checked_checkout<I, S>(
        &self,
        cwd: &std::path::Path,
        args: I,
        operation: &'static str,
    ) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.checked_with_timeout(cwd, args, operation, CHECKOUT_TIMEOUT)
            .await
    }

    async fn checked_with_timeout<I, S>(
        &self,
        cwd: &std::path::Path,
        args: I,
        operation: &'static str,
        timeout: Duration,
    ) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
        let mut command = tokio::process::Command::new("git");
        command
            .env_clear()
            .envs(std::env::vars().filter(|(name, _)| retain_inherited_environment(name.as_str())))
            .args(&args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "Never")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_ASKPASS", "/bin/false");
        if self.allow_local_sources {
            command
                .env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "protocol.file.allow")
                .env("GIT_CONFIG_VALUE_0", "always");
        } else {
            command.env("GIT_CONFIG_COUNT", "0");
        }
        #[cfg(unix)]
        unsafe {
            command.as_std_mut().pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        crate::install::check_materialization()?;
        let spawn = ManagedSpawnPermit::begin();
        let mut child = command.spawn().map_err(|error| {
            RuntimeError::unavailable(
                "git_spawn_failed",
                format!("start git {operation}: {error}"),
            )
        })?;
        let managed = spawn.register(child.id());
        let session = child.id().and_then(|pid| i32::try_from(pid).ok());
        let pipe_error = |detail| {
            if crate::install::is_materializing() {
                crate::command::command_join_error()
            } else {
                RuntimeError::unavailable("git_io_failed", detail)
            }
        };
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| pipe_error("git stdout was not piped"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| pipe_error("git stderr was not piped"))?;
        let stdout = tokio::spawn(read_bounded(stdout));
        let stderr = tokio::spawn(read_bounded(stderr));

        let status = tokio::select! {
            biased;
            () = crate::install::materialization_cancelled() => {
                crate::command::stop_command(&mut child, session).await?
                    .map_err(|_| crate::command::command_join_error())?;
                crate::command::confirm_command_joined(session, true).await?;
                return Err(crate::install::materialization_interrupted());
            }
            status = tokio::time::timeout(timeout, child.wait()) => match status {
                Ok(status) => status.map_err(|error| {
                    if crate::install::is_materializing() {
                        crate::command::command_join_error()
                    } else {
                        RuntimeError::unavailable("git_wait_failed", format!("wait for git {operation}: {error}"))
                    }
                })?,
                Err(_) => {
                    if crate::install::is_materializing() {
                        crate::command::stop_command(&mut child, session).await?
                            .map_err(|_| crate::command::command_join_error())?;
                        crate::command::confirm_command_joined(session, true).await?;
                    } else {
                        terminate_session(session);
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                    }
                    return Err(RuntimeError::unavailable("git_timeout", format!("git {operation} exceeded {} seconds", timeout.as_secs())));
                }
            }
        };
        if crate::install::is_materializing() {
            crate::command::confirm_command_joined(session, false).await?;
        }
        drop(managed);
        let stdout = join_output(stdout, operation).await?;
        let stderr = join_output(stderr, operation).await?;
        let output = GitOutput {
            stdout: clean(&stdout),
            stderr: clean(&stderr),
        };
        if !status.success() {
            return Err(RuntimeError::rejected(
                "git_failed",
                if output.stderr.is_empty() {
                    format!("git {operation} failed")
                } else {
                    format!("git {operation} failed: {}", output.stderr)
                },
            ));
        }
        Ok(output)
    }
}

fn retain_inherited_environment(name: &str) -> bool {
    !name.starts_with("GIT_")
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> std::io::Result<Vec<u8>> {
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok(retained);
        }
        let remaining = OUTPUT_LIMIT.saturating_sub(retained.len());
        retained.extend_from_slice(&buffer[..read.min(remaining)]);
    }
}

async fn join_output(
    task: tokio::task::JoinHandle<std::io::Result<Vec<u8>>>,
    operation: &'static str,
) -> Result<Vec<u8>> {
    task.await
        .map_err(|error| {
            RuntimeError::unavailable(
                "git_io_failed",
                format!("join git {operation} output: {error}"),
            )
        })?
        .map_err(|error| {
            RuntimeError::unavailable(
                "git_io_failed",
                format!("read git {operation} output: {error}"),
            )
        })
}

fn clean(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(unix)]
fn terminate_session(session: Option<i32>) {
    if let Some(session) = session {
        unsafe {
            libc::kill(-session, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn terminate_session(_session: Option<i32>) {}

pub(crate) fn is_resolved_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn resolve_loose_commit(repository: &std::path::Path, selector: &str) -> Option<String> {
    if !crate::worktree::repository_exists(repository).unwrap_or(false) {
        return None;
    }
    if is_resolved_commit(selector) {
        return loose_commit_object_exists(repository, selector).then(|| selector.to_owned());
    }
    let git_dir = repository.join(".git");
    let mut current = if selector == "HEAD" {
        read_small_git_file(&git_dir.join("HEAD"))?
    } else if selector.starts_with("refs/heads/") {
        read_loose_ref(&git_dir, selector)?
    } else {
        return None;
    };
    for _ in 0..4 {
        let trimmed = current.trim_end();
        if is_resolved_commit(trimmed) {
            return loose_commit_object_exists(repository, trimmed).then(|| trimmed.to_owned());
        }
        let target = trimmed.strip_prefix("ref: ")?;
        if !target.starts_with("refs/") {
            return None;
        }
        current = read_loose_ref(&git_dir, target)?;
    }
    None
}

fn read_loose_ref(git_dir: &std::path::Path, reference: &str) -> Option<String> {
    let relative = std::path::Path::new(reference);
    if !relative
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = git_dir.join(relative);
    let parent = path.parent()?;
    if !crate::agent_home::existing_parents_are_directories(git_dir, parent).unwrap_or(false) {
        return None;
    }
    read_small_git_file(&path)
}

fn read_small_git_file(path: &std::path::Path) -> Option<String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 256 {
        return None;
    }
    let mut contents = String::new();
    file.take(257).read_to_string(&mut contents).ok()?;
    (contents.len() <= 256).then_some(contents)
}

pub(crate) fn loose_commit_object_exists(repository: &std::path::Path, oid: &str) -> bool {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    if !is_resolved_commit(oid) || !crate::worktree::repository_exists(repository).unwrap_or(false)
    {
        return false;
    }
    let (prefix, rest) = oid.split_at(2);
    let path = repository.join(".git/objects").join(prefix).join(rest);
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let mut header = [0_u8; 7];
    flate2::read::ZlibDecoder::new(file)
        .read_exact(&mut header)
        .is_ok()
        && &header == b"commit "
}

/// Sync the newly created unpublished worktree checkout and its Git admin/ref/reflog
/// metadata in one concurrent wave so ext4 batches independent journal commits.
pub(crate) fn sync_added_worktree(
    git_dir: &std::path::Path,
    worktree: &std::path::Path,
    branch: &str,
) -> std::io::Result<()> {
    let mut files = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    crate::fs_durability::collect_tree(worktree, &mut files, &mut dirs)?;
    let linked = std::fs::read_to_string(worktree.join(".git"))?;
    if let Some(admin) = linked
        .strip_prefix("gitdir: ")
        .map(str::trim_end)
        .map(std::path::Path::new)
    {
        crate::fs_durability::collect_tree(admin, &mut files, &mut dirs)?;
        dirs.insert(git_dir.to_path_buf());
        for relative in [
            format!("refs/heads/{branch}"),
            format!("logs/refs/heads/{branch}"),
        ] {
            let entry = git_dir.join(relative);
            if std::fs::symlink_metadata(&entry).is_ok() {
                crate::fs_durability::collect_tree(&entry, &mut files, &mut dirs)?;
                let mut cursor = entry.parent();
                while let Some(dir) = cursor {
                    if !dir.starts_with(git_dir) {
                        break;
                    }
                    dirs.insert(dir.to_path_buf());
                    if dir == git_dir {
                        break;
                    }
                    cursor = dir.parent();
                }
            }
        }
    } else {
        crate::fs_durability::collect_tree(git_dir, &mut files, &mut dirs)?;
    }
    let mut targets: Vec<(std::path::PathBuf, bool)> = Vec::with_capacity(files.len() + dirs.len());
    targets.extend(files.into_iter().map(|path| (path, false)));
    targets.extend(dirs.into_iter().map(|path| (path, true)));
    crate::fs_durability::sync_batch(&targets, |(path, is_dir)| {
        if *is_dir {
            crate::fs_durability::sync_directory(path)
        } else {
            crate::fs_durability::sync_file(path)
        }
    })
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
