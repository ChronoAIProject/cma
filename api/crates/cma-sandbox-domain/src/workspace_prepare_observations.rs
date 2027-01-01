use crate::runtime_binding::RuntimeBinding;
use cma_sandbox_contract::workspace_prepare_observation::Observation;
use cma_types::content_digest;
use serde::{Deserialize, Serialize};

pub mod samples;
use samples::{sample_use, KeptSamples, SampleUse};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareObservation {
    pub observation: Observation,
    /// Zero-based retry count at the time of observation.
    pub attempt: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer_sha256: Option<String>,
}

impl WorkspacePrepareObservation {
    // formal: no decision — Keep the sample with the generation and the digest of the binding, as far as they are known.
    pub fn new(observation: Observation, attempt: u32, binding: Option<&RuntimeBinding>) -> Self {
        Self {
            observation,
            attempt,
            runtime_generation: binding.and_then(|runtime| runtime.provision_generation),
            writer_sha256: binding.and_then(|runtime| content_digest(runtime).ok()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareObservations {
    pub operation_id: String,
    pub request_sha256: String,
    /// The first failure committed under the Workspace's work authority.
    pub first: WorkspacePrepareObservation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<WorkspacePrepareObservation>,
}

impl WorkspacePrepareObservations {
    // formal: core — Pass the kept operation, request and terminal sample, then store the sample at the chosen place. | workspace_prepare_observations::samples::sample_use
    pub fn record(
        slot: &mut Option<Box<Self>>,
        operation_id: String,
        request_sha256: String,
        sample: WorkspacePrepareObservation,
        terminal: bool,
    ) {
        let kept = slot.as_deref().map(|kept| KeptSamples {
            operation_id: &kept.operation_id,
            request_sha256: &kept.request_sha256,
            has_terminal: kept.terminal.is_some(),
        });
        match (
            sample_use(kept, &operation_id, &request_sha256, terminal),
            slot,
        ) {
            (SampleUse::First { terminal }, slot) => {
                *slot = Some(Box::new(Self {
                    operation_id,
                    request_sha256,
                    terminal: terminal.then(|| sample.clone()),
                    first: sample,
                }));
            }
            (SampleUse::Terminal, Some(kept)) => kept.terminal = Some(sample),
            _ => {}
        }
    }
}
