use crate::{deliverable_reference_rules as rules, document_artifacts::digest};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_types::AgentId;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

const PREFIX: &str = "<!--cma-deliverable:v1:";
const SUFFIX: &str = "-->";
pub use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
pub use rules::{valid_artifact_id, MAX_ARTIFACT_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Invalid deliverable reference")]
pub struct InvalidDeliverableReference;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliverableReference {
    pub agent_id: AgentId,
    pub resource: DeliverableResource,
    pub name: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub sha256: String,
}

impl DeliverableReference {
    // formal: blocked — format! and the filename projection assemble the Markdown name from the supplied title. | deliverable_v1_wire_is_stable
    pub fn document(
        agent_id: AgentId,
        id: String,
        revision: &crate::document_artifacts::DocumentRevision,
    ) -> Self {
        Self {
            agent_id,
            resource: DeliverableResource::Document {
                id,
                revision: revision.revision,
            },
            name: format!("{}.md", file_name(&revision.title)),
            media_type: "text/markdown".into(),
            size_bytes: revision.size_bytes,
            sha256: revision.sha256.clone(),
        }
    }

    // formal: blocked — str::trim and the runtime wire path parser supply the spelling observations. The media validator supplies the recognized or opaque type. Reference rules bind those values and the recorded bounds.
    fn validate(&self) -> Result<(), InvalidDeliverableReference> {
        if !rules::reference_header(
            self.agent_id.as_str().len(),
            &self.name,
            self.name.trim() == self.name,
            self.sha256.as_bytes(),
        ) {
            return Err(InvalidDeliverableReference);
        }
        let valid = match &self.resource {
            DeliverableResource::LiveFile { path } => rules::live_reference(
                cma_runtime_wire::agent_filesystem::valid_path(path),
                path.len(),
                self.name == file_name(path.rsplit('/').next().unwrap_or("deliverable")),
                crate::media::allowed(path, &self.media_type),
                self.size_bytes,
                cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_BYTES,
            ),
            DeliverableResource::AgentArtifact { id } => {
                rules::artifact_reference(id, &self.media_type, self.size_bytes)
            }
            DeliverableResource::Document { id, revision } => rules::document_reference(
                id.as_bytes(),
                *revision,
                &self.media_type,
                self.size_bytes,
            ),
        };
        if !valid {
            return Err(InvalidDeliverableReference);
        }
        Ok(())
    }

    // formal: blocked — serde_json::to_vec and base64 URL_SAFE_NO_PAD encode the validated v1 wire record. marker_length checks the actual encoded length. | deliverable_v1_wire_is_stable
    pub fn marker(&self) -> Result<String, InvalidDeliverableReference> {
        self.validate()?;
        // V1 markers also need to remain readable by binaries during a rolling deployment.
        let mut stored = self.clone();
        stored.use_legacy_file_media();
        let bytes = serde_json::to_vec(&stored).map_err(|_| InvalidDeliverableReference)?;
        let encoded = URL_SAFE_NO_PAD.encode(bytes);
        if !rules::marker_length(encoded.len()) {
            return Err(InvalidDeliverableReference);
        }
        Ok(format!("{PREFIX}{encoded}{SUFFIX}"))
    }

    // formal: core — Apply the media replacement only to a live-file marker. | deliverable_reference_rules::legacy_media
    pub fn use_legacy_file_media(&mut self) {
        if let Some(replacement) = rules::legacy_media(matches!(
            self.resource,
            DeliverableResource::LiveFile { .. }
        )) {
            self.media_type = replacement.into();
        }
    }

    // formal: blocked — serde_json::to_vec encodes the identity tuple before SHA-256 computes the identifier. | deliverable_v1_wire_is_stable
    pub fn id(&self) -> Result<String, InvalidDeliverableReference> {
        let bytes = serde_json::to_vec(&(
            &self.agent_id,
            &self.resource,
            &self.sha256,
            self.size_bytes,
        ))
        .map_err(|_| InvalidDeliverableReference)?;
        Ok(format!("delivery_{}", digest(&bytes)))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeliverableDescription {
    pub reference: DeliverableReference,
    pub marker: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverableStatus {
    Ready,
    Unchecked,
    Changed,
    VersionChanged,
    Missing,
    Denied,
    NotReady,
    TooLarge,
    Unavailable,
}

#[derive(Serialize)]
#[serde(remote = "DeliverableStatus")]
#[serde(rename = "DeliverableStatus", rename_all = "snake_case")]
enum DeliverableStatusWire {
    Ready,
    Unchecked,
    Changed,
    VersionChanged,
    Missing,
    Denied,
    NotReady,
    TooLarge,
    Unavailable,
}

impl Serialize for DeliverableStatus {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DeliverableStatusWire::serialize(self, serializer)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AnswerDeliverable {
    pub id: String,
    pub reference: DeliverableReference,
    pub status: DeliverableStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnswerDeliverables {
    pub agent_id: AgentId,
    pub answer_id: String,
    pub turn_sequence: u64,
    pub items: Vec<AnswerDeliverable>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnswerDeliverableReading {
    pub agent_id: AgentId,
    pub answer_id: String,
    pub turn_sequence: u64,
    pub item: AnswerDeliverable,
}

// formal: blocked — String::push and str::trim supply Unicode assembly. The file-name rules select substitution, the length cut and the fallback. | deliverable_v1_wire_is_stable
pub fn file_name(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        let character = rules::file_character(character);
        if !rules::file_name_fits(result.len(), character.len_utf8()) {
            break;
        }
        result.push(character);
    }
    if rules::file_name_default(result.trim().is_empty(), result.as_str()) {
        "deliverable".into()
    } else {
        result.trim().to_owned()
    }
}

// formal: blocked — str::lines scans input, base64 and Serde decode v1 markers, and BTreeSet::insert supplies identity deduplication. The marker rules govern fence transitions, size, agent binding and retained count. | references_preserve_fences_and_owner
pub fn references(
    content: &str,
    agent: &AgentId,
) -> Result<Vec<DeliverableReference>, InvalidDeliverableReference> {
    let mut references = Vec::new();
    let mut identities = std::collections::BTreeSet::new();
    let mut fence: Option<(char, usize)> = None;
    for line in content.lines() {
        let trimmed = line.trim_start();
        let character = trimmed.chars().next().unwrap_or(' ');
        let count = trimmed
            .chars()
            .take_while(|value| *value == character)
            .count();
        let blank_tail = matches!(character, '`' | '~') && trimmed[count..].trim().is_empty();
        let step = rules::marker_line(fence, character, count, blank_tail);
        fence = step.fence;
        if !step.read_marker {
            continue;
        }
        let Some(encoded) = line
            .strip_prefix(PREFIX)
            .and_then(|value| value.strip_suffix(SUFFIX))
        else {
            continue;
        };
        if !rules::marker_length(encoded.len()) {
            return Err(InvalidDeliverableReference);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| InvalidDeliverableReference)?;
        let reference: DeliverableReference =
            serde_json::from_slice(&bytes).map_err(|_| InvalidDeliverableReference)?;
        reference.validate()?;
        if !rules::reference_owner(reference.agent_id.as_str(), agent.as_str()) {
            return Err(InvalidDeliverableReference);
        }
        if identities.insert(reference.id()?) {
            references.push(reference);
        }
        if !rules::reference_count(references.len()) {
            return Err(InvalidDeliverableReference);
        }
    }
    Ok(references)
}
