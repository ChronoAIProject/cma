use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use tokio::io::AsyncReadExt as _;

use crate::failure::{Result, RuntimeError};
use crate::paths::path_parts;
use crate::writer_fence::ManagedSpawnPermit;
use cma_runtime::filesystem_rules::{
    agent_home_lexical_prefix, checkpoint_capture_path_equal, descriptor_file_size_allowed,
    git_deadline, git_exit, git_inherited_key, git_loose_file, git_loose_ref_limit,
    git_loose_selector, git_object_header, git_output_character, git_output_chunk,
    git_output_operation, git_ref_components, git_retained_directory, git_session_group,
    git_session_started, git_source_config, git_symbolic_ref, git_worktree_admin,
    repository_commit_text, GitExit, GitLooseSelector,
};
use cma_runtime::fs_durability_rules::{durability_sync_target, SyncTarget};

pub(crate) struct GitOutput {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Copy)]
pub(crate) struct GitRunner {
    allow_local_sources: bool,
}

impl GitRunner {
    // formal: no decision — Retain the caller's source mode unchanged.
    pub(crate) fn new(allow_local_sources: bool) -> Self {
        Self {
            allow_local_sources,
        }
    }

    // formal: core — Use the ordinary Git deadline. | filesystem_rules::git_deadline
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
        self.checked_with_timeout(
            cwd,
            args,
            operation,
            Duration::from_secs(git_deadline(false)),
        )
        .await
    }

    // formal: core — Apply the checkout deadline to the original clone operation. | filesystem_rules::git_deadline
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

    // formal: core — Allow the original longer deadline to materialize the checkout. | filesystem_rules::git_deadline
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
        self.checked_with_timeout(
            cwd,
            args,
            operation,
            Duration::from_secs(git_deadline(true)),
        )
        .await
    }

    // formal: core — Apply the checked source mode, session and exit rules around the original child effects. | filesystem_rules::git_source_config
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
        let (config_count, local_protocol) = git_source_config(self.allow_local_sources);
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
            .env("GIT_ASKPASS", "/bin/false")
            // Finish checkout maintenance before setup takes its process snapshot.
            .env("GIT_CONFIG_COUNT", config_count)
            .env("GIT_CONFIG_KEY_0", "gc.autoDetach")
            .env("GIT_CONFIG_VALUE_0", "false")
            .env("GIT_CONFIG_KEY_1", "maintenance.autoDetach")
            .env("GIT_CONFIG_VALUE_1", "false");
        if let Some((key, value)) = local_protocol {
            command
                .env("GIT_CONFIG_KEY_2", key)
                .env("GIT_CONFIG_VALUE_2", value);
        }
        #[cfg(unix)]
        unsafe {
            command.as_std_mut().pre_exec(|| {
                if !git_session_started(libc::setsid()) {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let spawn = ManagedSpawnPermit::begin();
        let mut child = command.spawn().map_err(|error| {
            RuntimeError::unavailable(
                "git_spawn_failed",
                format!("start git {operation}: {error}"),
            )
        })?;
        let pid = child.id();
        let managed = spawn.register(pid);
        let mut session = SessionGuard(pid);
        let stdout = child.stdout.take().ok_or_else(|| {
            RuntimeError::unavailable("git_io_failed", "git stdout was not piped")
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            RuntimeError::unavailable("git_io_failed", "git stderr was not piped")
        })?;
        let stdout = tokio::spawn(read_bounded(stdout));
        let stderr = tokio::spawn(read_bounded(stderr));

        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(status) => {
                // A reaped leader's process ID can be reused by another session.
                session.0 = None;
                status.map_err(|error| {
                    RuntimeError::unavailable(
                        "git_wait_failed",
                        format!("wait for git {operation}: {error}"),
                    )
                })?
            }
            Err(_) => {
                terminate_session(session.0.take());
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(RuntimeError::unavailable(
                    "git_timeout",
                    format!("git {operation} exceeded {} seconds", timeout.as_secs()),
                ));
            }
        };
        drop(managed);
        let stdout = join_output(stdout, operation).await?;
        let stderr = join_output(stderr, operation).await?;
        let output = GitOutput {
            stdout: clean(&stdout),
            stderr: clean(&stderr),
        };
        match git_exit(status.success(), output.stderr.as_bytes()) {
            GitExit::Success => Ok(output),
            GitExit::Failure => Err(RuntimeError::rejected(
                "git_failed",
                format!("git {operation} failed"),
            )),
            GitExit::FailureWithDiagnostic => Err(RuntimeError::rejected(
                "git_failed",
                format!("git {operation} failed: {}", output.stderr),
            )),
        }
    }
}

// formal: core — Remove only keys with the original case-sensitive Git prefix. | filesystem_rules::git_inherited_key
fn retain_inherited_environment(name: &str) -> bool {
    git_inherited_key(name.as_bytes())
}

// formal: core — Keep reading to EOF even when the retained buffer is full. | filesystem_rules::git_output_chunk
async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> std::io::Result<Vec<u8>> {
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let read = reader.read(&mut buffer).await?;
        let Some(keep) = git_output_chunk(retained.len(), read) else {
            return Ok(retained);
        };
        retained.extend_from_slice(&buffer[..keep]);
    }
}

// formal: core — Preserve the distinct join and read failure observations. | filesystem_rules::git_output_operation
async fn join_output(
    task: tokio::task::JoinHandle<std::io::Result<Vec<u8>>>,
    operation: &'static str,
) -> Result<Vec<u8>> {
    task.await
        .map_err(|error| {
            let action = git_output_operation(true);
            RuntimeError::unavailable(
                "git_io_failed",
                format!("{action} git {operation} output: {error}"),
            )
        })?
        .map_err(|error| {
            let action = git_output_operation(false);
            RuntimeError::unavailable(
                "git_io_failed",
                format!("{action} git {operation} output: {error}"),
            )
        })
}

// formal: core — Apply the checked Unicode control projection before the original trim. | filesystem_rules::git_output_character
fn clean(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(git_output_character)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Kills the whole git session when its wait is abandoned before the leader is
/// reaped, as the timeout does, so no descendant keeps writing afterwards.
struct SessionGuard(Option<u32>);

impl Drop for SessionGuard {
    // formal: core — Release the recorded child to the checked session termination. | filesystem_rules::git_session_group
    fn drop(&mut self) {
        terminate_session(self.0.take());
    }
}

// formal: core — Signal only the checked process group of the recorded leader. | filesystem_rules::git_session_group
#[cfg(unix)]
fn terminate_session(session: Option<u32>) {
    if let Some(group) = git_session_group(session) {
        unsafe {
            libc::kill(group, libc::SIGKILL);
        }
    }
}

// formal: no decision — Retain the non-Unix no-op where Git has no POSIX session.
#[cfg(not(unix))]
fn terminate_session(_session: Option<u32>) {}

// formal: core — Require the original two lowercase Git object ID widths. | filesystem_rules::repository_commit_text
pub(crate) fn is_resolved_commit(value: &str) -> bool {
    repository_commit_text(value.as_bytes())
}

// formal: core — Follow the checked loose selector and bounded symbolic reference sequence. | filesystem_rules::git_loose_selector
pub(crate) fn resolve_loose_commit(repository: &std::path::Path, selector: &str) -> Option<String> {
    if !git_retained_directory(crate::worktree::repository_exists(repository)) {
        return None;
    }
    let git_dir = repository.join(".git");
    let mut current = match git_loose_selector(selector.as_bytes()) {
        GitLooseSelector::Object => {
            return loose_commit_object_exists(repository, selector).then(|| selector.to_owned());
        }
        GitLooseSelector::Head => read_small_git_file(&git_dir.join("HEAD"))?,
        GitLooseSelector::Branch => read_loose_ref(&git_dir, selector)?,
        GitLooseSelector::Refuse => return None,
    };
    for _ in 0..git_loose_ref_limit() {
        let trimmed = current.trim_end();
        if is_resolved_commit(trimmed) {
            return loose_commit_object_exists(repository, trimmed).then(|| trimmed.to_owned());
        }
        let start = git_symbolic_ref(trimmed.as_bytes())?;
        current = read_loose_ref(&git_dir, &trimmed[start..])?;
    }
    None
}

// formal: core — Require normal reference components and affirmative directory parents. | filesystem_rules::git_ref_components
fn read_loose_ref(git_dir: &std::path::Path, reference: &str) -> Option<String> {
    let relative = std::path::Path::new(reference);
    if !git_ref_components(&path_parts(relative)) {
        return None;
    }
    let path = git_dir.join(relative);
    let parent = path.parent()?;
    if !git_retained_directory(crate::agent_home::existing_parents_are_directories(
        git_dir, parent,
    )) {
        return None;
    }
    read_small_git_file(&path)
}

// formal: core — Require a held regular file and apply the same bound before and after reading. | filesystem_rules::git_loose_file
fn read_small_git_file(path: &std::path::Path) -> Option<String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let (bound, probe) = git_loose_file(meta.is_file(), meta.len())?;
    let mut contents = String::new();
    file.take(probe).read_to_string(&mut contents).ok()?;
    descriptor_file_size_allowed(contents.len() as u64, bound).then_some(contents)
}

// formal: core — Check the original object ID, held regular file and complete commit header. | filesystem_rules::git_object_header
pub(crate) fn loose_commit_object_exists(repository: &std::path::Path, oid: &str) -> bool {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    if !is_resolved_commit(oid)
        || !git_retained_directory(crate::worktree::repository_exists(repository))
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
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !durability_sync_target(SyncTarget::File, meta.is_file(), meta.is_dir()) {
        return false;
    }
    let mut header = [0_u8; 7];
    let read = flate2::read::ZlibDecoder::new(file).read_exact(&mut header);
    git_object_header(read, &header)
}

/// Sync the newly created unpublished worktree checkout and its Git admin/ref/reflog
/// metadata in one concurrent wave so ext4 batches independent journal commits.
// formal: core — Use the checked admin prefix and native parent scope for the original sync targets. | filesystem_rules::git_worktree_admin
pub(crate) fn sync_added_worktree(
    git_dir: &std::path::Path,
    worktree: &std::path::Path,
    branch: &str,
) -> std::io::Result<()> {
    let mut files = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    crate::fs_durability::collect_tree(worktree, &mut files, &mut dirs)?;
    let linked = std::fs::read_to_string(worktree.join(".git"))?;
    if let Some(start) = git_worktree_admin(linked.as_bytes()) {
        let admin = std::path::Path::new(linked[start..].trim_end());
        crate::fs_durability::collect_tree(admin, &mut files, &mut dirs)?;
        dirs.insert(git_dir.to_path_buf());
        let git_parts = path_parts(git_dir);
        for relative in [
            format!("refs/heads/{branch}"),
            format!("logs/refs/heads/{branch}"),
        ] {
            let entry = git_dir.join(relative);
            if std::fs::symlink_metadata(&entry).is_ok() {
                crate::fs_durability::collect_tree(&entry, &mut files, &mut dirs)?;
                let mut cursor = entry.parent();
                while let Some(dir) = cursor {
                    let parts = path_parts(dir);
                    if !agent_home_lexical_prefix(&parts, &git_parts) {
                        break;
                    }
                    dirs.insert(dir.to_path_buf());
                    if checkpoint_capture_path_equal(&parts, &git_parts) {
                        break;
                    }
                    cursor = dir.parent();
                }
            }
        }
    } else {
        crate::fs_durability::collect_tree(git_dir, &mut files, &mut dirs)?;
    }
    let mut targets = Vec::with_capacity(files.len() + dirs.len());
    targets.extend(files.into_iter().map(|path| (path, SyncTarget::File)));
    targets.extend(dirs.into_iter().map(|path| (path, SyncTarget::Directory)));
    crate::fs_durability::sync_batch(&targets, |(path, target)| match target {
        SyncTarget::File => crate::fs_durability::sync_file(path),
        SyncTarget::Directory => crate::fs_durability::sync_directory(path),
    })
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
