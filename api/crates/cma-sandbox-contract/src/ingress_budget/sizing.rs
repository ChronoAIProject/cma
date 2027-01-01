//! Checked requested-capacity manifests, separate from wire bytes and RSS.

use super::sizing_rules::{
    allocation_total, array_capacity, attachment_limit, channel_capacity, component_owner_capacity,
    initial_floors_fit, process_storage_capacity, same_class_bounds, scope_extension_storage,
    semaphore_storage_capacity, shared_owner_capacity, source_operation_storage, with_process_floor,
};
use crate::{AdapterError, Result};
use std::alloc::{Layout, LayoutError};
use std::num::NonZeroUsize;

pub const SIZING_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngressClass {
    Data,
    Transformation,
    Control,
}

/// An allocation phase's complete simultaneous peak, including its owners.
/// Callers derive each term from bounded input and the actual container layout.
#[derive(Debug, Clone, Copy)]
pub struct AllocationPlan {
    phase: &'static str,
    requested_bytes: usize,
}

impl AllocationPlan {
    pub fn new(phase: &'static str, simultaneous_allocations: &[usize]) -> Result<Self> {
        Self::checked(phase, simultaneous_allocations).map_err(Into::into)
    }

    // formal: core — Report the exact combined allowance or keep the original refusal phase. | ingress_budget::sizing_rules::allocation_total
    pub fn checked(
        phase: &'static str,
        simultaneous_allocations: &[usize],
    ) -> std::result::Result<Self, super::AdmissionRefusal> {
        let requested_bytes = allocation_total(simultaneous_allocations)
            .ok_or(super::AdmissionRefusal::InvalidPlan { phase })?;
        Ok(Self {
            phase,
            requested_bytes,
        })
    }

    // formal: core — Bind the extended plan to its original phase and actual checked byte count. | ingress_budget::sizing_rules::scope_extension_storage
    pub(super) fn checked_scope_extension(
        self,
        supported: bool,
        node: usize,
        lock: usize,
    ) -> std::result::Result<Self, super::AdmissionRefusal> {
        let requested_bytes = scope_extension_storage(supported, self.phase, self.requested_bytes, node, lock)
            .map_err(|phase| super::AdmissionRefusal::InvalidPlan { phase })?;
        Ok(Self { requested_bytes, ..self })
    }

    // formal: core — Preserve the original phase and the complete checked source charge. | ingress_budget::sizing_rules::source_operation_storage
    pub(super) fn checked_operation(
        self,
        future: usize,
        scope: usize,
    ) -> std::result::Result<Self, super::AdmissionRefusal> {
        let requested_bytes = source_operation_storage(self.phase, self.requested_bytes, future, scope)
            .map_err(|phase| super::AdmissionRefusal::InvalidPlan { phase })?;
        Ok(Self { requested_bytes, ..self })
    }

    // formal: no decision — Read the exact recorded phase.
    pub fn phase(self) -> &'static str {
        self.phase
    }

    // formal: no decision — Read the exact original planned bytes.
    pub fn requested_bytes(self) -> usize {
        self.requested_bytes
    }
}

/// Disjoint class ceilings under one root. Data cannot borrow either floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassBounds {
    total: usize,
    control: usize,
    transformation: usize,
    metadata: usize,
    maximum_attachments: Option<NonZeroUsize>,
}

impl ClassBounds {
    // formal: core — Compare every installed bound and the original optional attachment limit. | ingress_budget::sizing_rules::same_class_bounds
    pub(super) fn matches_installed(&self, other: &Self) -> bool {
        same_class_bounds(
            (self.total, self.control, self.transformation, self.metadata),
            (other.total, other.control, other.transformation, other.metadata),
            self.maximum_attachments(),
            other.maximum_attachments(),
        )
    }

    // formal: core — Observe the platform and original plans, then require the exact resident floors. | ingress_budget::sizing_rules::initial_floors_fit
    pub fn new(
        total: usize,
        concurrent_control: AllocationPlan,
        largest_transformation: AllocationPlan,
    ) -> Result<Self> {
        let control = concurrent_control.requested_bytes();
        let transformation = largest_transformation.requested_bytes();
        let metadata = AllocationPlan::new(
            "resident root and class metadata",
            &[
                super::classes::storage_bytes().map_err(AdapterError::from)?,
                super::root_storage::bootstrap().bytes(),
            ],
        )?
        .requested_bytes();
        if !initial_floors_fit(total, control, transformation, metadata) {
            return Err(invalid());
        }
        Ok(Self {
            total,
            control,
            transformation,
            metadata,
            maximum_attachments: None,
        })
    }

    // formal: no decision — Return the fixed sizing version.
    pub fn sizing_version(self) -> u32 {
        SIZING_VERSION
    }
    // formal: no decision — Read the exact root capacity.
    pub fn total_bytes(self) -> usize {
        self.total
    }
    // formal: core — Return the exact unreserved data capacity from the three admitted floors. | Validated ClassBounds | Initial admission and process-storage projection preserve the sum bound. | ingress_budget::sizing_rules::data_capacity
    pub fn data_bytes(self) -> usize {
        super::sizing_rules::data_capacity(self.total, self.control, self.transformation, self.metadata)
    }
    // formal: no decision — Read the original control floor.
    pub fn control_bytes(self) -> usize {
        self.control
    }
    // formal: no decision — Read the original transformation floor.
    pub fn transformation_bytes(self) -> usize {
        self.transformation
    }

    // formal: no decision — Read the original resident metadata floor.
    pub fn metadata_bytes(self) -> usize {
        self.metadata
    }

    // formal: core — Subtract the actual resident root and class pool allowances from the stored metadata. | Validated ClassBounds | Initial bounds include both layouts and process updates can only add to metadata. | ingress_budget::sizing_rules::process_storage_capacity
    pub fn process_storage_bytes(self) -> usize {
        process_storage_capacity(
            self.metadata,
            super::root_storage::bootstrap().bytes(),
            super::classes::storage_bytes().expect("bounds validate the platform layout"),
        )
    }

    /// Process-static allocations precede admitted load and outlive attachments.
    // formal: core — Preserve the original metadata and increase it only while both floors and data still fit. | ingress_budget::sizing_rules::with_process_floor
    pub fn with_process_storage(mut self, plan: AllocationPlan) -> Result<Self> {
        self.metadata = with_process_floor(
            self.total, self.control, self.transformation, self.metadata, plan.requested_bytes(),
        )
        .ok_or_else(invalid)?;
        Ok(self)
    }

    // formal: no decision — Read the original optional positive attachment limit.
    pub fn maximum_attachments(self) -> Option<usize> {
        self.maximum_attachments.map(NonZeroUsize::get)
    }

    // formal: core — Keep the exact positive attachment limit and reject zero. | Rust NonZeroUsize | The checked rule ensures the supplied value can be stored unchanged. | ingress_budget::sizing_rules::attachment_limit
    pub fn with_attachment_limit(mut self, maximum: usize) -> Result<Self> {
        let maximum = attachment_limit(maximum).ok_or_else(invalid)?;
        self.maximum_attachments = NonZeroUsize::new(maximum);
        Ok(self)
    }
}

// formal: core — Multiply by the exact element size and retain the original overflow refusal. | Rust layout observation | Pass the real type size to the checked product. | ingress_budget::sizing_rules::array_capacity
pub fn array_bytes<T>(capacity: usize) -> Result<usize> {
    array_capacity(capacity, size_of::<T>()).ok_or_else(invalid)
}

// formal: core — Charge the actual class pool layouts or return the original typed refusal. | Rust and Tokio layouts | Forward the original platform and layout observations. | ingress_budget::sizing_rules::semaphore_storage_capacity
pub fn semaphore_storage_bytes() -> std::result::Result<usize, super::AdmissionRefusal> {
    // Tokio 1.53.3 releases permits through the pinned std mutex.
    semaphore_storage_capacity(
        super::root_storage::SUPPORTS_PLATFORM_LAYOUT,
        size_of::<tokio::sync::Semaphore>(),
        2 * size_of::<usize>(),
        align_of::<tokio::sync::Semaphore>(),
        super::root_storage::LAZY_LOCK_BYTES,
    )
    .map_err(|phase| super::AdmissionRefusal::InvalidPlan { phase })
}

/// Both Arc headers, the payload layout and the separately shared reservation.
// formal: core — Add the exact payload and reservation Arc layouts. | Rust Layout | Both successful sizes fit in isize and their sum fits in usize. | ingress_budget::sizing_rules::shared_owner_capacity
pub fn shared_owner_bytes<T>() -> usize {
    shared_owner_capacity(
        shared_allocation_bytes::<T>(),
        shared_allocation_bytes::<super::ReservationBundle>(),
    )
}

pub(crate) fn shared_allocation_bytes<T>() -> usize {
    shared_allocation_layout(Layout::new::<T>())
        .expect("supported shared allocation layout")
        .size()
}

fn shared_allocation_layout(payload: Layout) -> std::result::Result<Layout, LayoutError> {
    // Rust 1.96.1 ArcInner is repr(C, align(2)). Layout arithmetic avoids
    // instantiating an oversized wrapper type when only its size is requested.
    let header = Layout::new::<[std::sync::atomic::AtomicUsize; 2]>().align_to(2)?;
    let (combined, _) = header.extend(payload)?;
    Ok(combined.pad_to_align())
}

/// Fixed payload and component-custody Arc layouts, including headers/padding.
/// Dynamic payload buffers and initialization scratch must be added separately.
// formal: core — Charge the original payload and reservation layouts together. | Rust Layout | Read the two layouts in original order and retain the exact layout refusal. | ingress_budget::sizing_rules::component_owner_capacity
pub fn component_shared_owner_bytes<T>() -> std::result::Result<usize, super::AdmissionRefusal> {
    let invalid = super::AdmissionRefusal::InvalidPlan {
        phase: "component shared owner layout",
    };
    let payload = shared_allocation_layout(Layout::new::<T>()).map_err(|_| invalid)?;
    let reservation =
        shared_allocation_layout(Layout::new::<super::IngressReservation>()).map_err(|_| invalid)?;
    component_owner_capacity(payload.size(), reservation.size()).ok_or(invalid)
}

/// Fallible initialization constructs exactly one returned owner. Its plan must
/// also include both branches' payload capacities and simultaneous scratch.
pub fn fallible_shared_owner_bytes<T, E>() -> usize {
    shared_owner_bytes::<T>().max(shared_owner_bytes::<E>())
}

/// Tokio 1.53's bounded MPSC uses 32 slots on 64-bit, 16 on 32-bit targets.
/// Include both boundary blocks and a speculative block per concurrent sender.
/// The channel Arc has two cache-padded fields (at most 128 bytes each), Notify,
/// the bounded semaphore, six pointer-sized fields and alignment padding.
pub fn channel_bytes<T>(capacity: usize, concurrent_senders: usize) -> Result<usize> {
    channel_bytes_checked::<T>(capacity, concurrent_senders).map_err(Into::into)
}

// formal: core — Charge the exact bounded channel layout or retain the original refusal phase. | Tokio and Rust layouts | Use the platform word width and the measured element, header and channel layouts. | ingress_budget::sizing_rules::channel_capacity
pub fn channel_bytes_checked<T>(
    capacity: usize,
    concurrent_senders: usize,
) -> std::result::Result<usize, super::AdmissionRefusal> {
    let channel = 3 * 128
        + size_of::<tokio::sync::Notify>()
        + size_of::<tokio::sync::Semaphore>()
        + size_of::<[usize; 8]>();
    channel_capacity(
        capacity,
        concurrent_senders,
        usize::BITS,
        size_of::<T>(),
        4 * size_of::<usize>(),
        align_of::<T>(),
        channel,
    )
    .ok_or(super::AdmissionRefusal::InvalidPlan {
        phase: "bounded channel layout",
    })
}

pub(super) fn invalid() -> AdapterError {
    super::diagnostic::make(
        AdapterError::Rejected,
        format_args!("ingress allocation plan exceeds its supported bounds"),
    )
}

#[cfg(test)]
#[path = "sizing_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "process_storage_tests.rs"]
mod process_storage_tests;
