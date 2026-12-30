use super::freeze::Manifest;
use super::input::MeasuredInput;
use super::records::{FactHead, MeasuredStream};
use super::MeasuredFormatError;
use crate::sandbox_metrics::{Binding, BindingKind, ProofStatus, Range};
use crate::sandbox_usage_evidence::{FrozenMeasuredMinute, MeasuredMinute, ObservedSupport};
use crate::usage_export::measured_publication_rules::{
    assignment_matches, binding_revokes_evidence, extend_support, metric_retains_evidence,
    refresh_decision, retained_manifest_matches, RefreshDecision,
};
use crate::usage_export::records::hash;

#[derive(Clone, Debug)]
pub struct PreviousEvidence {
    fact: MeasuredMinute,
    bindings: Vec<Binding>,
    support: Vec<(String, Binding)>,
    observations: Vec<ObservedSupport>,
}

/// Validate retained bytes before using them as the previous observation.
// formal: core — Serde decodes the retained record and retained_manifest_matches checks its custody facts. | usage_export::measured_publication_rules::retained_manifest_matches
pub fn read_previous_evidence(
    bytes: &[u8],
    stream: &MeasuredStream,
    minute: u64,
    head: &FactHead,
) -> Result<PreviousEvidence, MeasuredFormatError> {
    if hash(bytes) != head.evidence_id {
        return Err(MeasuredFormatError::Corrupt);
    }
    let retained: Manifest =
        serde_json::from_slice(bytes).map_err(|_| MeasuredFormatError::Corrupt)?;
    let original = &retained.input;
    let frozen = retained
        .frozen
        .as_ref()
        .ok_or(MeasuredFormatError::Corrupt)?;
    if !retained_manifest_matches(
        retained.version,
        retained.hold.is_none(),
        minute,
        original.minute,
        frozen.fact().bucket_start,
        [
            original.stream.id == stream.id,
            original.stream.source_stream == stream.source_stream,
            original.stream.source_epoch == stream.source_epoch,
            original.stream.owner == stream.owner,
            original.stream.owner_issuer == stream.owner_issuer,
            original.stream.namespace == stream.namespace,
            original.stream.sandbox_id == stream.sandbox_id,
            original.resource == head.resource,
        ],
    ) || hash(
        &serde_json::to_vec(&(frozen.fact(), &head.resource))
            .map_err(|_| MeasuredFormatError::Corrupt)?,
    ) != head.input_digest
    {
        return Err(MeasuredFormatError::Corrupt);
    }
    Ok(PreviousEvidence {
        fact: frozen.fact().clone(),
        bindings: original.bindings.clone(),
        support: original.binding_segments(),
        observations: frozen
            .observed_support()
            .map_err(|_| MeasuredFormatError::Corrupt)?,
    })
}

impl MeasuredInput {
    // formal: core — The replay gate and coverage decision use proved rules. Binding and sample support supply the observations. | usage_export::measured_publication_rules::refresh_decision
    pub(super) fn refresh_hold(
        &self,
        frozen: Option<&FrozenMeasuredMinute>,
        complete: bool,
    ) -> Result<Option<String>, MeasuredFormatError> {
        match refresh_decision(
            self.predecessor.is_some(),
            self.previous_evidence.is_some(),
            complete,
            frozen.is_some(),
        )
        .map_err(|_| MeasuredFormatError::Corrupt)?
        {
            RefreshDecision::First => return Ok(None),
            RefreshDecision::MissingSource => return Ok(Some("refresh_source_unavailable".into())),
            RefreshDecision::CompareEvidence => {}
        };
        let previous = self
            .previous_evidence
            .as_ref()
            .ok_or(MeasuredFormatError::Corrupt)?;
        let frozen = frozen.ok_or(MeasuredFormatError::Corrupt)?;
        let observations = frozen
            .observed_support()
            .map_err(|_| MeasuredFormatError::Corrupt)?;
        let current = frozen.fact();
        let current_support = self.binding_segments();
        for (index, (old, new)) in previous
            .fact
            .metrics
            .iter()
            .zip(&current.metrics)
            .enumerate()
        {
            let old_coverage: u128 = old
                .covered_binding_ms
                .parse()
                .map_err(|_| MeasuredFormatError::Corrupt)?;
            let new_coverage: u128 = new
                .covered_binding_ms
                .parse()
                .map_err(|_| MeasuredFormatError::Corrupt)?;
            let still_proved = new_coverage >= old_coverage
                && old.quantity.is_some()
                && new.quantity.is_some()
                && self.retains_support(previous, &current_support, index)
                && retains_samples(previous, &current_support, &observations, index);
            if !metric_retains_evidence(
                old_coverage,
                new_coverage,
                old.quantity.is_some(),
                still_proved,
            ) && !self.invalidates_bindings(previous, index)
            {
                return Ok(Some("refresh_evidence_incomplete".into()));
            }
        }
        Ok(None)
    }

    // formal: core — Sorted intervals extend continuous coverage through the proved single-step rule. | usage_export::measured_publication_rules::extend_support
    fn retains_support(
        &self,
        previous: &PreviousEvidence,
        current: &[(String, Binding)],
        metric: usize,
    ) -> bool {
        let kind = if metric == 2 {
            BindingKind::Home
        } else {
            BindingKind::Compute
        };
        let minute = Range {
            from: self.minute,
            to: self.minute + 60,
        };
        previous
            .support
            .iter()
            .filter(|(_, binding)| {
                binding.kind == kind
                    && binding.proof_status == ProofStatus::Verified
                    && binding.sandbox_id == self.stream.sandbox_id
                    && binding.owner_subject == self.stream.owner
            })
            .all(|(id, old)| {
                let old_range = old.range(minute.to).intersect(minute);
                let mut intervals: Vec<_> = current
                    .iter()
                    .filter(|(new_id, new)| {
                        new_id == id
                            && new.revision >= old.revision
                            && new.proof_status == ProofStatus::Verified
                            && same_assignment(old, new)
                    })
                    .map(|(_, new)| new.range(minute.to).intersect(old_range))
                    .collect();
                intervals.sort_by_key(|range| range.from);
                let mut covered_to = old_range.from;
                for interval in intervals {
                    let Some(end) = extend_support(covered_to, interval) else {
                        break;
                    };
                    covered_to = end;
                }
                covered_to >= old_range.to
            })
    }

    // formal: core — A binding must have a newer revocation for the same physical and owner assignment. | usage_export::measured_publication_rules::binding_revokes_evidence
    fn invalidates_bindings(&self, previous: &PreviousEvidence, metric: usize) -> bool {
        let kind = if metric == 2 {
            BindingKind::Home
        } else {
            BindingKind::Compute
        };
        let relevant: Vec<_> = previous
            .bindings
            .iter()
            .filter(|b| {
                b.kind == kind
                    && b.proof_status == ProofStatus::Verified
                    && b.sandbox_id == self.stream.sandbox_id
                    && b.owner_subject == self.stream.owner
            })
            .collect();
        // Absence is not revocation. Only a fenced, newer attribution decision
        // can withdraw the support supplied by the original binding records.
        !relevant.is_empty()
            && relevant.iter().all(|old| {
                self.bindings.iter().any(|new| {
                    binding_revokes_evidence(
                        new.id == old.id
                            && new.physical_key() == old.physical_key()
                            && new.sandbox_id == old.sandbox_id
                            && new.owner_subject == old.owner_subject,
                        old.revision,
                        new.revision,
                        new.proof_status == ProofStatus::Unattributed,
                    )
                })
            })
    }
}

// formal: blocked — f64 total ordering and interval coverage are used for observed sample support.
fn retains_samples(
    previous: &PreviousEvidence,
    current: &[(String, Binding)],
    observations: &[ObservedSupport],
    metric: usize,
) -> bool {
    previous
        .observations
        .iter()
        .filter(|old| old.metric.index() == metric)
        .all(|old| {
            let Some((id, binding)) = previous
                .support
                .iter()
                .find(|(_, binding)| binding.id == old.binding_id)
            else {
                return false;
            };
            let mut intervals: Vec<_> = observations
                .iter()
                .filter(|new| {
                    new.metric == old.metric
                        && current.iter().any(|(new_id, new_binding)| {
                            new_binding.id == new.binding_id
                                && new_id == id
                                && new_binding.revision >= binding.revision
                                && same_assignment(binding, new_binding)
                        })
                })
                .flat_map(|new| new.intervals.iter().copied())
                .collect();
            intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            old.intervals.iter().all(|&(from, to)| {
                let mut covered_to = from;
                for &(start, end) in &intervals {
                    if start > covered_to {
                        break;
                    }
                    covered_to = covered_to.max(end);
                }
                covered_to >= to
            })
        })
}

// formal: core — Project binding identities and require every coordinate to match. | usage_export::measured_publication_rules::assignment_matches
fn same_assignment(old: &Binding, new: &Binding) -> bool {
    assignment_matches([
        old.kind == new.kind,
        old.physical_key() == new.physical_key(),
        old.deployment == new.deployment,
        old.native_sandbox_uid == new.native_sandbox_uid,
        old.pod_name == new.pod_name,
        old.pod_uid == new.pod_uid,
        old.volume_name == new.volume_name,
        old.volume_uid == new.volume_uid,
        old.claim_uid == new.claim_uid,
        old.sandbox_id == new.sandbox_id,
        old.owner_subject == new.owner_subject,
        old.runtime_container_id == new.runtime_container_id,
        old.restart_count == new.restart_count,
        old.runtime_generation == new.runtime_generation,
    ])
}
