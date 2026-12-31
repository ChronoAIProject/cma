use crate::{deliverable_reference_rules as rules, document_artifacts::digest};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_types::AgentId;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use rules::{ReferenceResource, MARKER_PREFIX, MARKER_SUFFIX};
pub use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
pub use rules::{valid_artifact_id, MAX_ARTIFACT_BYTES};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(not(verus_keep_ghost), error("Invalid deliverable reference"))]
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
    // formal: core — Render the document title with the shared filename rule and carry the retained revision fields. | deliverable_reference_rules::rendered_file_name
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

    // formal: core — The runtime path parser and media validator supply the external observations. reference_header checks metadata, and reference_resource derives the live filename and applies the policy for the decoded variant. | deliverable_reference_rules::reference_resource
    fn validate(&self) -> Result<(), InvalidDeliverableReference> {
        if !rules::reference_header(
            self.agent_id.as_str().len(),
            &self.name,
            self.sha256.as_bytes(),
        ) {
            return Err(InvalidDeliverableReference);
        }
        let valid = match &self.resource {
            DeliverableResource::LiveFile { path } => {
                let valid_path = cma_runtime_wire::agent_filesystem::valid_path(path);
                rules::reference_resource(
                    ReferenceResource::LiveFile {
                        path,
                        path_valid: valid_path,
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

    // formal: core — Preserve the actual serialized identity tuple before hashing it with the shared digest. | deliverable_reference_rules::delivery_identity_bytes
    pub fn id(&self) -> Result<String, InvalidDeliverableReference> {
        let encoded = serde_json::to_vec(&(
            &self.agent_id,
            &self.resource,
            &self.sha256,
            self.size_bytes,
        ));
        let bytes = rules::delivery_identity_bytes(encoded)?;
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

// formal: core — rendered_file_name decides the sanitized prefix, trimming and fallback. | deliverable_reference_rules::rendered_file_name
pub fn file_name(value: &str) -> String {
    rules::rendered_file_name(value)
}

// formal: core — str::lines and Serde supply the line and codec observations. marker_fence_line checks indentation, delimiter runs and blank tails, marker_payload checks framing, and reference_owner and retain_reference check the Agent and first occurrence. | deliverable_reference_rules::marker_fence_line
pub fn references(
    content: &str,
    agent: &AgentId,
) -> Result<Vec<DeliverableReference>, InvalidDeliverableReference> {
    let mut references = Vec::new();
    let mut identities = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in content.lines() {
        let step = rules::marker_fence_line(fence, line);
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
        rules::retain_reference(&mut identities, &mut references, id, reference)
            .ok_or(InvalidDeliverableReference)?;
    }
    Ok(references)
}
