//! Retain bounded classifications of stderr for one correlated ACP open call.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use sha2::{digest::Output, Digest, Sha256};
use tokio::time::Instant;

const MAX_LINE: usize = 1024;
const MAX_TAIL: usize = 8;
const MAX_OVERLAPPING_OPENS: usize = 8;
const CAPTURE_WINDOW: Duration = Duration::from_secs(60);
const STDERR_DRAIN_WINDOW: Duration = Duration::from_millis(25);

pub(in crate::bridge) struct OpenDiagnostics {
    agent_sha256: String,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    attempt: u64,
    pending: Option<Pending>,
    overlapping: Vec<Output<Sha256>>,
    saw_open: bool,
    lost_correlation: bool,
}

struct Pending {
    id: Output<Sha256>,
    session_new: bool,
    capture_stderr: bool,
    deadline: Instant,
    rpc_error: Option<i64>,
    line: Vec<u8>,
    oversized: bool,
    tail: VecDeque<&'static str>,
}

#[derive(Deserialize)]
struct Frame<'a> {
    jsonrpc: Option<&'a str>,
    #[serde(default, borrow)]
    method: Option<std::borrow::Cow<'a, str>>,
    #[serde(default, borrow)]
    id: Option<&'a serde_json::value::RawValue>,
    #[serde(default, borrow)]
    result: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow)]
    error: Option<RpcError<'a>>,
}

#[derive(Deserialize)]
struct RpcError<'a> {
    code: i64,
    #[serde(borrow)]
    data: Option<&'a serde_json::value::RawValue>,
}

impl Frame<'_> {
    fn call_id(&self) -> Option<Output<Sha256>> {
        // Normalize JSON escaping and keep numeric and string IDs distinct.
        let id = self.id?.get();
        let mut hash = Sha256::new();
        if id.starts_with('"') {
            let decoded: String = serde_json::from_str(id).ok()?;
            hash.update(b"string:");
            hash.update(decoded.as_bytes());
        } else {
            let decoded: i64 = serde_json::from_str(id).ok()?;
            hash.update(b"integer:");
            hash.update(decoded.to_be_bytes());
        }
        Some(hash.finalize())
    }

    fn is_open(&self) -> bool {
        self.jsonrpc == Some("2.0")
            && matches!(
                self.method.as_deref(),
                Some("session/new" | "session/load" | "session/resume")
            )
    }
}

impl State {
    fn take_failure(&mut self) -> Option<(Pending, u64)> {
        self.pending.as_ref()?.rpc_error?;
        self.pending.take().map(|pending| (pending, self.attempt))
    }

    fn start_open(&mut self, frame: Frame<'_>) {
        if self.lost_correlation {
            return;
        }
        let Some(id) = frame.call_id() else {
            self.lose_correlation();
            return;
        };
        let first_open = !std::mem::replace(&mut self.saw_open, true);
        if let Some(pending) = self.pending.take() {
            self.overlapping.push(pending.id);
        }
        if !self.overlapping.is_empty() {
            if self.overlapping.len() == MAX_OVERLAPPING_OPENS || self.overlapping.contains(&id) {
                self.lose_correlation();
            } else {
                self.overlapping.push(id);
            }
            return;
        }
        let session_new = frame.method.as_deref() == Some("session/new");
        self.attempt = self.attempt.saturating_add(1);
        self.pending = Some(Pending {
            id,
            session_new,
            // A stdout reply does not drain the independent stderr pipe. Bytes
            // from a previous open can arrive during any subsequent open.
            capture_stderr: session_new && first_open,
            deadline: Instant::now() + CAPTURE_WINDOW,
            rpc_error: None,
            line: Vec::new(),
            oversized: false,
            tail: VecDeque::new(),
        });
    }

    fn lose_correlation(&mut self) {
        self.lost_correlation = true;
        self.pending = None;
        self.overlapping.clear();
    }
}

impl OpenDiagnostics {
    pub(in crate::bridge) fn new(agent_id: &str) -> Self {
        Self {
            agent_sha256: format!("{:x}", Sha256::digest(agent_id.as_bytes())),
            state: Mutex::new(State::default()),
        }
    }

    pub(in crate::bridge) fn process_spawned(&self, elapsed: Duration) {
        tracing::info!(
            parent: None,
            event = "acp_startup",
            phase = "process_spawned",
            agent_sha256 = %self.agent_sha256,
            elapsed_ms = elapsed.as_millis(),
            "ACP bridge process spawned"
        );
    }

    pub(in crate::bridge) fn input(&self, bytes: &[u8]) {
        let frame = serde_json::from_slice::<Frame<'_>>(bytes).ok();
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        // End the failed call's drain window before sending any new input.
        let failed = state.take_failure();
        if let Some(frame) = frame.filter(Frame::is_open) {
            state.start_open(frame);
        }
        drop(state);
        if let Some((failed, attempt)) = failed {
            self.emit(failed, attempt);
        }
    }

    pub(in crate::bridge) fn stderr(&self, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let Some(pending) = state.pending.as_mut() else {
            return;
        };
        if !pending.capture_stderr || Instant::now() >= pending.deadline {
            return;
        }
        for &byte in bytes {
            if byte == b'\n' {
                pending.finish_line();
            } else if !pending.oversized {
                if pending.line.len() == MAX_LINE {
                    pending.line.clear();
                    pending.oversized = true;
                } else {
                    pending.line.push(byte);
                }
            }
        }
    }

    pub(in crate::bridge) fn output(self: &Arc<Self>, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.pending.is_none() && state.overlapping.is_empty() {
            return;
        }
        let Ok(frame) = serde_json::from_slice::<Frame<'_>>(bytes) else {
            return;
        };
        if frame.jsonrpc != Some("2.0")
            || frame.method.is_some()
            || frame.result.is_some() == frame.error.is_some()
        {
            return;
        }
        let Some(id) = frame.call_id() else {
            return;
        };
        if let Some(index) = state.overlapping.iter().position(|open| *open == id) {
            state.overlapping.swap_remove(index);
            return;
        }
        let Some(pending) = state.pending.as_mut().filter(|open| open.id == id) else {
            return;
        };
        if pending.rpc_error.is_some() {
            return;
        }
        let Some(error) = frame
            .error
            .filter(|_| pending.session_new && Instant::now() < pending.deadline)
        else {
            state.pending = None;
            return;
        };
        if let Some(raw) = error.data {
            self.observe_native_open(pending.id, raw);
        }
        pending.rpc_error = Some(error.code);
        if !pending.capture_stderr {
            let failed = state.take_failure();
            drop(state);
            if let Some((failed, attempt)) = failed {
                self.emit(failed, attempt);
            }
            return;
        }
        let deadline = pending.deadline.min(Instant::now() + STDERR_DRAIN_WINDOW);
        pending.deadline = deadline;
        let attempt = state.attempt;
        drop(state);
        // Drain the independent stderr pipe without delaying transport output.
        let diagnostics = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let failed = {
                let mut state = diagnostics
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if state.attempt != attempt {
                    return;
                }
                state.take_failure()
            };
            if let Some((failed, attempt)) = failed {
                diagnostics.emit(failed, attempt);
            }
        });
    }

    fn observe_native_open(&self, id: Output<Sha256>, raw: &serde_json::value::RawValue) {
        #[derive(Deserialize)]
        struct Data {
            #[serde(rename = "nativeOpen")]
            calls: std::collections::HashMap<String, (String, u32)>,
        }
        // Treat even a provider reporting diagnostics as untrusted. Only emit
        // known methods, known classes and an integer duration.
        if raw.get().len() > 512 {
            return;
        }
        let Ok(data) = serde_json::from_str::<Data>(raw.get()) else {
            return;
        };
        for method in [
            "thread/start",
            "thread/name/set",
            "model/list",
            "config/read",
        ] {
            if let Some((class, elapsed_ms)) = data.calls.get(method) {
                if matches!(
                    class.as_str(),
                    "ok" | "rpc_error"
                        | "timeout"
                        | "control_closed"
                        | "missing_thread_id"
                        | "mcp_handshake_timeout"
                        | "mcp_list_timeout"
                        | "mcp_handshake_failed"
                        | "required_mcp_failed"
                ) {
                    tracing::warn!(target: "runtime_acp_startup", parent: None,
                        agent_sha256 = %self.agent_sha256, rpc_id_sha256 = %format_args!("{id:x}"),
                        phase = "session/new", method, class = class.as_str(), elapsed_ms,
                        "ACP native Open operation");
                }
            }
        }
    }

    fn emit(&self, mut pending: Pending, attempt: u64) {
        let Some(rpc_error) = pending.rpc_error else {
            return;
        };
        pending.finish_line();
        let stderr_source = if pending.capture_stderr {
            "first_open_window"
        } else {
            "previous_open_on_bridge"
        };
        tracing::warn!(target: "runtime_acp_startup", parent: None,
            agent_sha256 = %self.agent_sha256, attempt, rpc_id_sha256 = %format_args!("{:x}", pending.id),
            rpc_error, stderr_tail = ?pending.tail, stderr_source,
            "ACP session/new rejected");
    }
}

impl Pending {
    fn finish_line(&mut self) {
        let classification = if self.oversized {
            Some("oversized_line_redacted")
        } else if self.line.is_empty() {
            None
        } else {
            Some(classify(&self.line))
        };
        if let Some(classification) = classification {
            if self.tail.len() == MAX_TAIL {
                self.tail.pop_front();
            }
            self.tail.push_back(classification);
        }
        self.line.clear();
        self.oversized = false;
    }
}

fn classify(line: &[u8]) -> &'static str {
    // Only static names may leave this boundary. Exception messages, arbitrary
    // stack frames, paths, identifiers, and credential values stay out of logs.
    for word in line.split(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_') {
        match word {
            b"EAGAIN" => return "EAGAIN",
            b"ENOENT" => return "ENOENT",
            b"EACCES" => return "EACCES",
            b"EPERM" => return "EPERM",
            b"EBUSY" => return "EBUSY",
            b"ENOSPC" => return "ENOSPC",
            b"EMFILE" => return "EMFILE",
            b"ECONNREFUSED" => return "ECONNREFUSED",
            b"ECONNRESET" => return "ECONNRESET",
            b"ETIMEDOUT" => return "ETIMEDOUT",
            b"EPIPE" => return "EPIPE",
            b"AbortError" => return "AbortError",
            b"SyntaxError" => return "SyntaxError",
            b"TypeError" => return "TypeError",
            b"RangeError" => return "RangeError",
            b"ReferenceError" => return "ReferenceError",
            _ => {}
        }
    }
    "line_redacted"
}

#[cfg(test)]
#[path = "bridge_open_diagnostics_tests.rs"]
mod tests;
