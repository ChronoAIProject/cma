use std::io::{BufRead as _, Read as _};
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", test))]
use std::time::Duration;

use cma_runtime_wire::agent::ConversationSnapshot;
#[cfg(target_os = "linux")]
use cma_runtime_wire::ConversationId;
use sha2::{Digest, Sha256};

use crate::command::hex;
use crate::failure::{Result, RuntimeError};

const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_OPENING_BYTES: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 100_000;
#[cfg(target_os = "linux")]
const DEFERRED_PERSIST_WAIT: Duration = Duration::from_secs(3);
#[cfg(any(target_os = "linux", test))]
const DEFERRED_PERSIST_POLL: Duration = Duration::from_millis(15);
#[cfg(target_os = "linux")]
const DEFERRED_PERSIST_SETTLE: Duration = Duration::from_millis(25);

#[cfg(test)]
fn capture(agent_home: &Path) -> Result<ConversationSnapshot> {
    let sessions = agent_home.join("sessions");
    let path = newest_file(&sessions)?.ok_or_else(|| {
        RuntimeError::rejected(
            "conversation_not_found",
            "agent home contains no conversation record",
        )
    })?;
    capture_file(&path)
}

/// Snapshot exports must select the admitted conversation, including when a
/// newer child session also exists. A duplicate identity is ambiguous, not newest-wins.
pub(crate) fn capture_named(agent_home: &Path, expected: &str) -> Result<ConversationSnapshot> {
    let path = named_file(agent_home, expected)?;
    let captured = capture_file(&path)?;
    if captured.conversation_id != expected {
        return Err(RuntimeError::rejected(
            "conversation_changed",
            "snapshot conversation identity changed during export",
        ));
    }
    Ok(captured)
}

pub(crate) fn verify_named(agent_home: &Path, expected: &str) -> Result<()> {
    let path = named_file(agent_home, expected)?;
    verify_jsonl_integrity(&path, expected)
}

fn verify_jsonl_integrity(path: &Path, expected: &str) -> Result<()> {
    let metadata = std::fs::metadata(path).map_err(capture_io("inspect conversation"))?;
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err(RuntimeError::rejected(
            "conversation_too_large",
            format!("conversation exceeds {MAX_ARCHIVE_BYTES} bytes"),
        ));
    }
    let file = std::fs::File::open(path).map_err(capture_io("open conversation"))?;
    let mut reader = std::io::BufReader::new(file.take(MAX_ARCHIVE_BYTES + 1));
    let mut line = Vec::new();
    let mut total_bytes = 0_u64;
    let mut verified_header = false;
    loop {
        line.clear();
        let read = reader
            .read_until(b'\n', &mut line)
            .map_err(capture_io("read conversation"))?;
        if read == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(read as u64);
        if total_bytes > MAX_ARCHIVE_BYTES {
            return Err(RuntimeError::rejected(
                "conversation_too_large",
                format!("conversation exceeds {MAX_ARCHIVE_BYTES} bytes"),
            ));
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| corrupt_conversation("conversation contains invalid UTF-8"))?;
        let trimmed = text.trim();
        if !verified_header {
            if line.len() as u64 > MAX_OPENING_BYTES {
                return Err(corrupt_conversation("conversation header exceeds limit"));
            }
            let value: serde_json::Value = serde_json::from_str(trimmed)
                .map_err(|_| corrupt_conversation("conversation header is not valid JSON"))?;
            let header_id = value
                .get("payload")
                .and_then(|payload| payload.get("id"))
                .and_then(serde_json::Value::as_str);
            if header_id != Some(expected) {
                return Err(corrupt_conversation(
                    "conversation header does not match admitted identity",
                ));
            }
            verified_header = true;
        } else if !trimmed.is_empty() {
            serde_json::from_str::<serde_json::Value>(trimmed)
                .map_err(|_| corrupt_conversation("conversation contains malformed JSON line"))?;
        }
    }
    if !verified_header {
        return Err(corrupt_conversation("conversation file is empty"));
    }
    Ok(())
}

fn corrupt_conversation(detail: &'static str) -> RuntimeError {
    RuntimeError::rejected("conversation_corrupt", detail)
}

/// If startup deferred flushing an empty conversation, wait briefly for the
/// conversation header to appear before closing stdin or stopping the process.
#[cfg(target_os = "linux")]
pub(crate) async fn wait_before_quiesce(
    bridge: &crate::bridge::Bridge,
    home: &str,
    confirmed: Option<&ConversationId>,
) {
    if !bridge.persist_deferred() {
        return;
    }
    let Some(id) = confirmed else {
        return;
    };
    let waited = wait_named_present(Path::new(home), &id.0, DEFERRED_PERSIST_WAIT, || {
        bridge.is_ended()
    })
    .await;
    if waited && !bridge.is_ended() {
        tokio::time::sleep(DEFERRED_PERSIST_SETTLE).await;
    }
}

#[cfg(any(target_os = "linux", test))]
async fn wait_named_present(
    agent_home: &Path,
    expected: &str,
    timeout: Duration,
    ended: impl Fn() -> bool,
) -> bool {
    if verify_named(agent_home, expected).is_ok() {
        return false;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if ended() || tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(DEFERRED_PERSIST_POLL).await;
        if verify_named(agent_home, expected).is_ok() {
            return true;
        }
    }
}

/// Carry the verified retained conversation directory into a staged owner home.
/// The slot must already be quiescent so the source can no longer append.
pub(crate) fn stage_retained(agent_home: &Path, stage: &Path, expected: &str) -> Result<()> {
    verify_named(agent_home, expected)?;
    let source = agent_home.join("sessions");
    let destination = stage.join("sessions");
    let files = session_files(&source)?;
    crate::fs_durability::create_dir(&destination).map_err(capture_io("create staged sessions"))?;
    for file in files {
        let relative = file.strip_prefix(&source).map_err(|_| {
            RuntimeError::rejected("sessions_invalid", "session escaped the retained directory")
        })?;
        let target = destination.join(relative);
        crate::agent_home::ensure_parents(
            &destination,
            target.parent().expect("staged session has a parent"),
        )?;
        std::fs::copy(&file, &target).map_err(capture_io("copy retained session"))?;
    }
    crate::fs_durability::sync_tree(&destination).map_err(capture_io("sync staged sessions"))?;
    verify_named(stage, expected)
}

fn named_file(agent_home: &Path, expected: &str) -> Result<PathBuf> {
    let mut matched = None;
    for path in session_files(&agent_home.join("sessions"))? {
        let file = std::fs::File::open(&path).map_err(capture_io("open conversation header"))?;
        let mut opening = Vec::new();
        std::io::BufReader::new(file)
            .take(MAX_OPENING_BYTES + 1)
            .read_until(b'\n', &mut opening)
            .map_err(capture_io("read conversation header"))?;
        if conversation_id(&opening).as_deref() == Some(expected) && matched.replace(path).is_some()
        {
            return Err(RuntimeError::rejected(
                "conversation_ambiguous",
                "snapshot contains duplicate conversation identities",
            ));
        }
    }
    matched.ok_or_else(|| {
        RuntimeError::rejected(
            "conversation_not_found",
            "agent home does not contain the admitted conversation",
        )
    })
}

fn capture_file(path: &Path) -> Result<ConversationSnapshot> {
    let metadata = std::fs::metadata(path).map_err(capture_io("inspect conversation"))?;
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err(RuntimeError::rejected(
            "conversation_too_large",
            format!("conversation exceeds {MAX_ARCHIVE_BYTES} bytes"),
        ));
    }
    let mut archive = Vec::with_capacity(metadata.len() as usize);
    std::fs::File::open(path)
        .map_err(capture_io("open conversation"))?
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut archive)
        .map_err(capture_io("read conversation"))?;
    if archive.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(RuntimeError::rejected(
            "conversation_too_large",
            format!("conversation exceeds {MAX_ARCHIVE_BYTES} bytes"),
        ));
    }
    let conversation_id = conversation_id(&archive).ok_or_else(|| {
        RuntimeError::rejected(
            "conversation_id_missing",
            "newest conversation record does not name its conversation",
        )
    })?;
    Ok(ConversationSnapshot {
        conversation_id,
        archive_sha256: hex(&Sha256::digest(&archive)),
        archive,
    })
}

#[cfg(test)]
fn newest_file(root: &Path) -> Result<Option<PathBuf>> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for path in session_files(root)? {
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map_err(capture_io("inspect conversation timestamp"))?;
        if newest
            .as_ref()
            .is_none_or(|(time, prior)| (modified, &path) > (*time, prior))
        {
            newest = Some((modified, path));
        }
    }
    Ok(newest.map(|(_, path)| path))
}

fn session_files(root: &Path) -> Result<Vec<PathBuf>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let metadata = std::fs::symlink_metadata(root).map_err(capture_io("inspect sessions"))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(RuntimeError::rejected(
            "sessions_invalid",
            "agent sessions path is not a directory",
        ));
    }
    let mut pending = vec![root.to_path_buf()];
    let mut visited = 0_usize;
    let mut files = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).map_err(capture_io("list sessions"))? {
            let entry = entry.map_err(capture_io("read sessions entry"))?;
            visited += 1;
            if visited > MAX_ENTRIES {
                return Err(RuntimeError::rejected(
                    "sessions_too_large",
                    "agent sessions tree contains too many entries",
                ));
            }
            let kind = entry
                .file_type()
                .map_err(capture_io("inspect sessions entry"))?;
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    Ok(files)
}

fn conversation_id(bytes: &[u8]) -> Option<String> {
    let mut first = Vec::new();
    std::io::BufReader::new(bytes)
        .take(MAX_OPENING_BYTES + 1)
        .read_until(b'\n', &mut first)
        .ok()?;
    if first.len() as u64 > MAX_OPENING_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&first).ok()?;
    value
        .get("payload")?
        .get("id")?
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .map(str::to_string)
}

fn capture_io(operation: &'static str) -> impl FnOnce(std::io::Error) -> RuntimeError + Copy {
    move |error| {
        RuntimeError::unavailable("conversation_io_failed", format!("{operation}: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_rollout_is_captured_with_its_own_id_and_digest() {
        let home = std::env::temp_dir().join(format!("cma-conversation-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("sessions/2026/09")).unwrap();
        let bytes = br#"{"payload":{"id":"conversation-7"}}
{"event":"answer"}
"#;
        std::fs::write(home.join("sessions/2026/09/rollout.jsonl"), bytes).unwrap();
        let snapshot = capture(&home).unwrap();
        assert_eq!(snapshot.conversation_id, "conversation-7");
        assert_eq!(snapshot.archive, bytes);
        assert_eq!(snapshot.archive_sha256, hex(&Sha256::digest(bytes)));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn retained_conversation_must_have_exactly_one_matching_header() {
        let root = std::env::temp_dir().join(format!("cma-conversation-{}", uuid::Uuid::new_v4()));
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let write_header = |file: &str, id: &str| {
            std::fs::write(
                sessions.join(file),
                serde_json::to_vec(&serde_json::json!({"payload": {"id": id}})).unwrap(),
            )
            .unwrap();
        };
        write_header("original.jsonl", "conversation-7");
        write_header("subagent.jsonl", "conversation-8");
        verify_named(&root, "conversation-7").unwrap();
        assert_eq!(
            verify_named(&root, "missing").unwrap_err().code,
            "conversation_not_found"
        );
        write_header("duplicate.jsonl", "conversation-7");
        assert_eq!(
            verify_named(&root, "conversation-7").unwrap_err().code,
            "conversation_ambiguous"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verify_named_rejects_corrupt_jsonl_lines_and_allows_valid_multiline() {
        let root = std::env::temp_dir().join(format!("cma-conversation-{}", uuid::Uuid::new_v4()));
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let file = sessions.join("rollout.jsonl");

        std::fs::write(
            &file,
            b"{\"payload\":{\"id\":\"conv-1\"}}\n\n{\"event\":\"answer\"}\n",
        )
        .unwrap();
        verify_named(&root, "conv-1").unwrap();

        std::fs::write(&file, b"{CORRUPT_JSON\n").unwrap();
        let err = verify_named(&root, "conv-1").unwrap_err();
        assert_eq!(err.code, "conversation_not_found");
        assert!(!err.retryable);

        std::fs::write(&file, b"{\"payload\":{\"id\":\"conv-1\"}}\n{CORRUPT_JSON\n").unwrap();
        let err = verify_named(&root, "conv-1").unwrap_err();
        assert_eq!(err.code, "conversation_corrupt");
        assert!(!err.retryable);

        std::fs::write(
            &file,
            b"{\"payload\":{\"id\":\"conv-1\"}}\n{\"event\":\"partial",
        )
        .unwrap();
        let err = verify_named(&root, "conv-1").unwrap_err();
        assert_eq!(err.code, "conversation_corrupt");
        assert!(!err.retryable);

        std::fs::write(&file, b"{\"payload\":{\"id\":\"conv-1\"}}\n\xff\xfe\n").unwrap();
        let err = verify_named(&root, "conv-1").unwrap_err();
        assert_eq!(err.code, "conversation_corrupt");
        assert!(!err.retryable);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn wait_named_present_handles_immediate_delayed_and_ended_paths() {
        let root = std::env::temp_dir().join(format!("cma-conversation-{}", uuid::Uuid::new_v4()));
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let line = serde_json::to_vec(&serde_json::json!({"payload": {"id": "conv-1"}})).unwrap();
        let file = sessions.join("rollout.jsonl");

        assert!(
            !wait_named_present(&root, "conv-1", Duration::from_secs(1), || true).await,
            "ended bridge must exit immediately without waiting"
        );

        let writer_file = file.clone();
        let writer_line = line.clone();
        let writer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            std::fs::write(&writer_file, &writer_line).unwrap();
        });
        assert!(
            wait_named_present(&root, "conv-1", Duration::from_secs(1), || false).await,
            "delayed header write must be observed before deadline"
        );
        writer.await.unwrap();

        assert!(
            !wait_named_present(&root, "conv-1", Duration::from_secs(1), || false).await,
            "already-present header must return immediately without sleeping"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
