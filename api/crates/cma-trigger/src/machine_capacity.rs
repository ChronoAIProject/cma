//! Machine Included admission through the selected-pool and release ports.

use async_trait::async_trait;

use crate::machine_capacity_rules::{
    machine_pool_capacity, machine_released_capacity, MachinePoolCapacity, MachinePoolObservation,
};

#[async_trait]
pub trait InlineMachineCapacitySource: Send + Sync {
    type Capacity: Send;

    async fn selected_pool(&self) -> MachinePoolObservation<Self::Capacity>;

    fn released_machine_image_is_immutable(&self) -> Option<bool>;
}

/// Resolve capacity for an inline Trigger on the Machine lane.
// formal: blocked — async_trait pool lookup and released-runtime observation.
// Source precedence and immutable-image eligibility use the proved rules.
pub async fn resolve_inline_machine_capacity<Capacity: Send>(
    source: &dyn InlineMachineCapacitySource<Capacity = Capacity>,
    bootstrap: Capacity,
) -> Option<Capacity> {
    match machine_pool_capacity(source.selected_pool().await) {
        MachinePoolCapacity::Selected(capacity) => Some(capacity),
        MachinePoolCapacity::ReadRelease => {
            machine_released_capacity(source.released_machine_image_is_immutable(), bootstrap)
        }
        MachinePoolCapacity::Refused => None,
    }
}
