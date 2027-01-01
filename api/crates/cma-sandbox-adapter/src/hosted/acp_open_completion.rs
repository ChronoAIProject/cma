//! A completed open is usable only on its original process and configuration.
use super::acp_evidence as rules;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Opt-in contract demonstrated by a provider against its pinned runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedOpenCompletionProtocol {
    V1,
}

#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompletionReceipt {
    complete: bool,
    version: u64,
    session_id: String,
    challenge: String,
    binding_digest: String,
    process_nonce: String,
    open_generation: String,
    session_generation: u64,
}

impl CompletionReceipt {
    // formal: no decision — Preserve the original open completion projection or storage operation in binding.
    pub fn binding(&self) -> (&str, &str) {
        (&self.session_id, &self.binding_digest)
    }
    // formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::only_a_fresh_bound_receipt_proves_the_same_open
    pub fn authentic(&self, conversation: &str, challenge: &str, digest: &str) -> bool {
        rules::completion_envelope(
            self.complete,
            self.version,
            &self.session_id,
            conversation,
            &self.challenge,
            challenge,
            &self.binding_digest,
            digest,
            self.session_generation,
        ) && uuid4(&self.process_nonce)
            && uuid4(&self.open_generation)
    }
    // formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::only_a_fresh_bound_receipt_proves_the_same_open
    pub fn same_owner(&self, current: &Self) -> bool {
        current.complete == self.complete
            && current.version == self.version
            && rules::completion_owner(
                (
                    &self.session_id,
                    &self.binding_digest,
                    &self.process_nonce,
                    &self.open_generation,
                    self.session_generation,
                ),
                (
                    &current.session_id,
                    &current.binding_digest,
                    &current.process_nonce,
                    &current.open_generation,
                    current.session_generation,
                ),
            )
    }
}

/// What an initialized bridge proves about its own completed opens when the
/// caller holds no conversation identifier.
pub enum CurrentOpen {
    /// Exactly one completed, live open on this bridge process, with this
    /// Agent's exact binding. It is the open an interrupted attempt created.
    Adopt(String),
    /// An open is still running on this bridge; retry instead of duplicating it.
    InFlight,
    /// A correlated current response reports no completed or pending opens.
    Empty,
    /// A legacy peer explicitly lacks the current-open action.
    Legacy,
    /// Nothing provable: an older runtime, no open, several, or another binding.
    Unproven,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CurrentOpens {
    version: u64,
    challenge: String,
    process_nonce: String,
    opening: bool,
    sessions: Vec<CurrentSession>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentSession {
    session_id: String,
    binding_digest: String,
}

// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::unrelated_or_pending_conversation_is_never_adopted
pub fn current_choice(
    opens: &CurrentOpens,
    challenge: &str,
    digest: &str,
) -> Result<CurrentOpen, EncodingError> {
    if !rules::current_scope(
        opens.version,
        &opens.challenge,
        challenge,
        opens.sessions.len(),
    ) || !uuid4(&opens.process_nonce)
        || opens.sessions.iter().any(|session| {
            !rules::current_width(session.session_id.len(), session.binding_digest.len())
                || session.session_id.chars().any(char::is_control)
        })
    {
        return Err(EncodingError);
    }
    if opens.opening {
        return Ok(CurrentOpen::InFlight);
    }
    Ok(match opens.sessions.as_slice() {
        [] => CurrentOpen::Empty,
        [only] if only.binding_digest == digest => CurrentOpen::Adopt(only.session_id.clone()),
        _ => CurrentOpen::Unproven,
    })
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct EncodingError;

// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
fn sort_keys(value: &Value, depth: usize) -> Result<usize, EncodingError> {
    if !rules::digest_depth(depth, value.is_number()) {
        return Err(EncodingError);
    }
    let mut count = 0usize;
    match value {
        Value::Object(values) => {
            count = values.len();
            for value in values.values() {
                count = count
                    .checked_add(sort_keys(value, depth + 1)?)
                    .ok_or(EncodingError)?;
            }
        }
        Value::Array(values) => {
            for value in values {
                count = count
                    .checked_add(sort_keys(value, depth + 1)?)
                    .ok_or(EncodingError)?;
            }
        }
        _ => {}
    }
    Ok(count)
}

struct DigestWriter {
    hash: Sha256,
    bytes: usize,
}

impl std::io::Write for DigestWriter {
    // formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if !rules::digest_room(self.bytes, bytes.len()) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        self.bytes += bytes.len();
        self.hash.update(bytes);
        Ok(bytes.len())
    }
    // formal: no decision — Preserve the original open completion projection or storage operation in flush.
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// formal: blocked — Read admitted snapshots without allocating a second canonical object. | SHA-256 and Serde byte writer | Require the validated shape and account every separator before hashing. | acp_evidence_tests::all_dialogue_digest_vectors
pub struct PreparedDigest<'a> {
    cwd: &'a str,
    servers: &'a [Value],
    keys: usize,
}

impl<'a> PreparedDigest<'a> {
    // formal: blocked — Borrow the same server tree for admission and hashing. | std::path, Serde, checked key count | Only accepted absolute roots with at most 32 servers reach canonical emission. | acp_evidence_tests::all_dialogue_digest_vectors
    pub fn prepare(cwd: &'a str, servers: &'a [Value]) -> Result<Self, EncodingError> {
        if !std::path::Path::new(cwd).is_absolute() || servers.len() > 32 {
            return Err(EncodingError);
        }
        let keys = servers.iter().try_fold(0usize, |total, value| {
            total.checked_add(sort_keys(value, 0)?).ok_or(EncodingError)
        })?;

        Ok(Self { cwd, servers, keys })
    }
    // formal: no decision — Preserve the original open completion projection or storage operation in keys.
    pub fn keys(&self) -> usize {
        self.keys
    }
    // formal: blocked — Write the admitted snapshot in canonical order. | Serde UTF-16 ordering and SHA-256 | Preserve the reference vectors and use digest_room on each actual write before the hash absorbs it. | acp_evidence_tests::all_dialogue_digest_vectors
    pub fn finish(self) -> Result<String, EncodingError> {
        let Self { cwd, servers, .. } = self;
        use std::{fmt::Write as _, io::Write as _};
        let mut writer = DigestWriter {
            hash: Sha256::new(),
            bytes: 0,
        };
        let encoded = (|| -> std::io::Result<()> {
            writer.write_all(b"{\"cwd\":")?;
            serde_json::to_writer(&mut writer, cwd)?;
            writer.write_all(b",\"mcpServers\":[")?;
            for (index, server) in servers.iter().enumerate() {
                if index != 0 {
                    writer.write_all(b",")?;
                }
                write_canonical(&mut writer, server)?;
            }
            writer.write_all(b"]}")
        })();
        encoded.map_err(|_| EncodingError)?;
        let mut digest = String::with_capacity(67);
        write!(&mut digest, "v1:{:x}", writer.hash.finalize())
            .expect("String formatting is infallible");
        Ok(digest)
    }
}
// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
fn write_canonical(writer: &mut DigestWriter, value: &Value) -> std::io::Result<()> {
    use std::io::Write as _;
    match value {
        Value::Object(object) => {
            let mut keys = Vec::with_capacity(object.len());
            keys.extend(object.keys());
            keys.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            writer.write_all(b"{")?;
            for (index, key) in keys.into_iter().enumerate() {
                if index != 0 {
                    writer.write_all(b",")?;
                }
                serde_json::to_writer(&mut *writer, key)?;
                writer.write_all(b":")?;
                write_canonical(writer, &object[key])?;
            }
            writer.write_all(b"}")
        }
        Value::Array(values) => {
            writer.write_all(b"[")?;
            for (index, value) in values.iter().enumerate() {
                if index != 0 {
                    writer.write_all(b",")?;
                }
                write_canonical(writer, value)?;
            }
            writer.write_all(b"]")
        }
        Value::Number(_) => Err(std::io::ErrorKind::InvalidData.into()),
        _ => serde_json::to_writer(writer, value).map_err(std::io::Error::other),
    }
}

// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
pub fn binding_digest(cwd: &str, servers: &[Value]) -> Result<String, EncodingError> {
    if !std::path::Path::new(cwd).is_absolute() || servers.len() > 32 {
        return Err(EncodingError);
    }
    let canonical = canonical_json(&json!({"cwd":cwd, "mcpServers":servers}))?;
    if canonical.len() > 65_536 {
        return Err(EncodingError);
    }
    Ok(format!("v1:{:x}", Sha256::digest(canonical.as_bytes())))
}

// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
pub fn canonical_json(value: &Value) -> Result<String, EncodingError> {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<_> = object.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            let fields = keys
                .into_iter()
                .map(|key| Ok(format!("{}:{}", json!(key), canonical_json(&object[key])?)))
                .collect::<Result<Vec<_>, EncodingError>>()?;
            Ok(format!("{{{}}}", fields.join(",")))
        }
        Value::Array(values) => Ok(format!(
            "[{}]",
            values
                .iter()
                .map(canonical_json)
                .collect::<Result<Vec<_>, EncodingError>>()?
                .join(",")
        )),
        // Current typed HTTP descriptors have no numbers. Never assume that
        // Rust numeric serialization equals ECMAScript numeric serialization.
        Value::Number(_) => Err(EncodingError),
        _ => Ok(value.to_string()),
    }
}

// formal: blocked — Compare the challenged generation and binding before adoption. | Strict typed JSON receipt, UUID, budgeted key sorting and SHA-256 | Compare the challenged generation and binding before adoption. Preserve canonical digest ordering across both allocation modes. | acp_evidence_tests::all_dialogue_digest_vectors
pub fn uuid4(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| {
        let mut canonical = [0; 36];
        id.get_version_num() == 4
            && id.get_variant() == uuid::Variant::RFC4122
            && id.hyphenated().encode_lower(&mut canonical) == value
    })
}
