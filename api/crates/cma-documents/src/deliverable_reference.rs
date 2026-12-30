use crate::{deliverable_reference_rules as rules, document_artifacts::digest};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_types::AgentId;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use rules::{ReferenceResource, MARKER_PREFIX, MARKER_SUFFIX};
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

    // formal: core — str::trim, the runtime path parser and the media validator supply the observations. reference_header checks metadata, file_basename_start chooses the live slice, and reference_resource applies the exact policy for the decoded variant. | deliverable_reference_rules::reference_resource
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
            DeliverableResource::LiveFile { path } => {
                let valid_path = cma_runtime_wire::agent_filesystem::valid_path(path);
                let start = rules::file_basename_start(path.as_bytes());
                let filename = file_name(&path[start..]);
                rules::reference_resource(
                    ReferenceResource::LiveFile {
                        path,
                        path_valid: valid_path,
                        filename: &filename,
                        media_allowed: crate::media::allowed(path, &self.media_type),
                        limit: cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_BYTES,
                    },
                    &self.name, &self.media_type, self.size_bytes,
                )
            }
            DeliverableResource::AgentArtifact { id } => rules::reference_resource(
                ReferenceResource::AgentArtifact { id },
                &self.name, &self.media_type, self.size_bytes,
            ),
            DeliverableResource::Document { id, revision } => rules::reference_resource(
                ReferenceResource::Document { id, revision: *revision },
                &self.name, &self.media_type, self.size_bytes,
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
        Ok(format!("{MARKER_PREFIX}{encoded}{MARKER_SUFFIX}"))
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

// formal: core — file_name_prefix selects the exact sanitized UTF-8 prefix. str::trim supplies the trimmed view and file_name_default selects the fallback from the original bounded name. | deliverable_reference_rules::file_name_prefix
pub fn file_name(value: &str) -> String {
    let result = rules::file_name_prefix(value);
    let trimmed = result.trim();
    if rules::file_name_default(trimmed.is_empty(), result.as_str()) {
        "deliverable".into()
    } else {
        trimmed.to_owned()
    }
}

// formal: core — str::lines and Serde supply decoded v1 markers and DeliverableReference::id serializes and hashes the identity. marker_payload checks exact framing, reference_owner checks the actual Agent, and reference_retention checks first occurrence and the retained cap. | deliverable_reference_rules::marker_payload
pub fn references(
    content: &str,
    agent: &AgentId,
) -> Result<Vec<DeliverableReference>, InvalidDeliverableReference> {
    let mut references = Vec::new();
    let mut identities = Vec::new();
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
        let Some(encoded) = rules::marker_payload(line.as_bytes()) else {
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
        let id = reference.id()?;
        if rules::reference_retention(&identities, &id).ok_or(InvalidDeliverableReference)? {
            identities.push(id);
            references.push(reference);
        }
    }
    Ok(references)
}
