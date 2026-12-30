use super::records::{BindingProof, FactHead, MeasuredStream};
use super::replay::PreviousEvidence;
use crate::sandbox_metrics::{Binding, ProofStatus, Range};
use crate::sandbox_usage_evidence::ExpectedMinute;
use crate::usage_export::measured_publication_rules::{
    binding_bridge_action, bridge_bounds, observation_range, BindingBridgeAction,
};
use crate::usage_export::records::{Captured, ResourceSnapshot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredInput {
    pub stream: MeasuredStream,
    pub minute: u64,
    pub replay: bool,
    pub mapping_revision: i64,
    pub captures: Vec<Captured>,
    pub bindings: Vec<Binding>,
    pub bridges: Vec<BindingProof>,
    pub expected: ExpectedMinute,
    pub resource: ResourceSnapshot,
    pub hold: Option<String>,
    pub predecessor: Option<FactHead>,
    #[serde(skip)]
    pub previous_evidence: Option<PreviousEvidence>,
}

impl MeasuredInput {
    // formal: core — The store supplies a retained minute bounded below u64::MAX - 180. | usage_export::measured_publication_rules::observation_range
    pub fn range(&self) -> Range {
        observation_range(self.minute)
    }

    // formal: no decision — Drop original segment labels and retain segment order.
    pub fn bindings(&self) -> Vec<Binding> {
        self.binding_segments()
            .into_iter()
            .map(|(_, binding)| binding)
            .collect()
    }

    // formal: core — Select the bridge action and clip approved intervals. | usage_export::measured_publication_rules::binding_bridge_action
    pub fn binding_segments(&self) -> Vec<(String, Binding)> {
        let mut result = Vec::new();
        for binding in &self.bindings {
            let sandbox_matches = binding.sandbox_id == self.stream.sandbox_id;
            let owner_matches = binding.owner_subject == self.stream.owner;
            let mut proofs = self
                .bridges
                .iter()
                .filter(|p| p.binding.id == binding.id)
                .peekable();
            let bridge_found = sandbox_matches && owner_matches && proofs.peek().is_some();
            match binding_bridge_action(sandbox_matches, owner_matches, bridge_found) {
                BindingBridgeAction::KeepForeign => {
                    result.push((binding.id.clone(), binding.clone()));
                }
                BindingBridgeAction::WithdrawAttribution => {
                    let mut binding = binding.clone();
                    binding.proof_status = ProofStatus::Unattributed;
                    result.push((binding.id.clone(), binding));
                }
                BindingBridgeAction::UseSegments => {
                    for proof in proofs {
                        let original_id = binding.id.clone();
                        let mut binding = binding.clone();
                        binding.id = format!("{}/{:016x}", binding.id, proof.verified_from);
                        let bounds = bridge_bounds(
                            binding.range(u64::MAX),
                            Range {
                                from: proof.verified_from,
                                to: proof.verified_until,
                            },
                        );
                        binding.valid_from = bounds.from;
                        binding.valid_until = Some(bounds.to);
                        result.push((original_id, binding));
                    }
                }
            }
        }
        result
    }
}
