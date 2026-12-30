//! Custody and attribution of the retained inputs for one measured minute.

use super::{
    records::{BindingProof, MeasuredStream},
    MeasuredFormatError,
};
use crate::{
    sandbox_metrics::{Binding, BindingKind, Range},
    sandbox_usage_evidence::ExpectedMinute,
    usage_export::{
        measured_preparation_rules::{
            incarnation_matches, incarnation_update, lifecycle_hold, lifecycle_slice,
            measured_bridge_update, measured_input_identity, Generation, Incarnation,
        },
        records::{Captured, ResourceSnapshot, Stream},
    },
};

// formal: core — Retained Serde stream records supply identity to measured_input_identity. | measured_usage::measured_preparation_preserves_input_custody
pub fn measured_source_matches(source: &Stream, stream: &MeasuredStream) -> bool {
    measured_input_identity(
        [&source.source_epoch, &source.owner, &source.namespace],
        [&stream.source_epoch, &stream.owner, &stream.namespace],
    )
}

pub struct MinutePreparation {
    pub expected: ExpectedMinute,
    pub resource: ResourceSnapshot,
    pub hold: Option<&'static str>,
}

impl MinutePreparation {
    // formal: blocked — Captured includes Serde and cma-types identifiers. The pure identity, interval and hold rules are measured_input_identity, lifecycle_slice and lifecycle_hold, with incarnation_update governing resource transitions. | measured_usage::measured_preparation_preserves_input_custody
    pub fn from_captures(
        stream: &MeasuredStream,
        source: &Stream,
        window: Range,
        captures: &[Captured],
    ) -> Result<Self, MeasuredFormatError> {
        let mut minute = Self {
            expected: ExpectedMinute {
                sandbox_id: stream.sandbox_id.clone(),
                owner: stream.owner.clone(),
                bucket_start: window.from,
                compute: vec![],
                home: vec![],
            },
            resource: ResourceSnapshot::default(),
            hold: None,
        };
        let mut covered_until = window.from;
        for capture in captures {
            let event = &capture.source;
            if !measured_input_identity(
                [
                    &capture.stream_id,
                    event.owner.as_str(),
                    event.sandbox_id.as_str(),
                ],
                [&source.id, &stream.owner, &stream.sandbox_id],
            ) {
                return Err(MeasuredFormatError::Corrupt);
            }
            let (range, hold) = lifecycle_slice(
                Range {
                    from: event.started_at,
                    to: event.ended_at,
                },
                window,
                covered_until,
                capture.source_gap,
            );
            minute.hold = hold.or(minute.hold);
            covered_until = range.to;
            if event.allocation.running {
                minute.expected.compute.push(range);
                minute.merge_resource(&capture.resource, BindingKind::Compute);
            }
            if event.allocation.disk_gib > 0 {
                minute.expected.home.push(range);
                minute.merge_resource(&capture.resource, BindingKind::Home);
            }
        }
        minute.hold = lifecycle_hold(covered_until, window.to, minute.hold);
        Ok(minute)
    }

    /// Update resource custody before recording a rejected bridge, as on replay.
    // formal: blocked — Binding::physical_key formats a String and Binding contains floating point. incarnation_matches and measured_bridge_update prove custody and the separate residual and retention actions. | measured_usage::measured_preparation_preserves_input_custody
    pub fn retain_bridge(
        &mut self,
        captures: &[Captured],
        binding: &Binding,
        bridge: &BindingProof,
    ) -> bool {
        let kind = binding.kind;
        let incoming = incarnation(&bridge.resource, kind);
        let current = incarnation_matches(incarnation(&self.resource, kind), incoming);
        let residual = captures
            .iter()
            .any(|capture| incarnation_matches(incarnation(&capture.resource, kind), incoming));
        let identity = measured_input_identity(
            [
                &bridge.binding.id,
                &bridge.binding.sandbox_id,
                &bridge.binding.owner_subject,
            ],
            [&binding.id, &binding.sandbox_id, &binding.owner_subject],
        );
        let physical = (current || residual)
            && identity
            && bridge.binding.physical_key() == binding.physical_key();
        let update = measured_bridge_update(current, residual, identity, physical);
        if update.merge_residual {
            self.merge_resource(&bridge.resource, kind);
        }
        self.hold = update.hold.or(self.hold);
        update.hold.is_none()
    }

    // formal: core — Apply incarnation_update to the selected Serde resource pair and update its hold. | measured_usage::measured_preparation_preserves_input_custody
    fn merge_resource(&mut self, source: &ResourceSnapshot, kind: BindingKind) {
        let current = incarnation(&self.resource, kind);
        let incoming = incarnation(source, kind);
        let update = incarnation_update(
            current.id.is_some(),
            incarnation_matches(current, incoming),
            incoming,
        );
        if update.replace {
            match kind {
                BindingKind::Compute => {
                    self.resource.runtime_id.clone_from(&source.runtime_id);
                    self.resource.runtime_generation = source.runtime_generation;
                }
                BindingKind::Home => {
                    self.resource.home_id.clone_from(&source.home_id);
                    self.resource
                        .home_generation
                        .clone_from(&source.home_generation);
                }
            }
        }
        self.hold = update.hold.or(self.hold);
    }
}

// formal: no decision — Project the selected pair of resource fields.
pub(super) fn incarnation(resource: &ResourceSnapshot, kind: BindingKind) -> Incarnation<'_> {
    match kind {
        BindingKind::Compute => Incarnation {
            id: resource.runtime_id.as_deref(),
            generation: Generation::Runtime(resource.runtime_generation),
        },
        BindingKind::Home => Incarnation {
            id: resource.home_id.as_deref(),
            generation: Generation::Home(resource.home_generation.as_deref()),
        },
    }
}
