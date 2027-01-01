//! Borrowed sizing for the pinned schema's owned containers and decode scratch.

use crate::hosted::live::runtime_decode;
use crate::ingress_budget::diagnostic::text;
use crate::ingress_budget::{
    sizing::shared_owner_bytes, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope, OwnedWork, ReservationBundle,
};
use serde_json::Value;

use crate::hosted_acp_typed as shape_owner;
use crate::hosted_acp_typed_policy::typed_peak;

// formal: core — Select the larger of the actual maximum typed work and diagnostic overlap. | hosted::acp_typed_policy::typed_peak
pub(super) fn maximum_working_bytes() -> crate::Result<usize> {
    let maximum = Shape(shape_owner::maximum_shape());
    // Credit-error scanning and typed result decoding are sequential.
    Ok(typed_peak(maximum.working()?, 3 * super::super::MAX_FRAME_BYTES + 1024))
}

#[cfg(test)]
// formal: core — Select the larger retained coefficient for the maximum node count. | hosted::acp_typed_policy::typed_peak
pub(super) fn maximum_retained_bytes() -> crate::Result<usize> {
    // A map pair consumes two nodes, while an array element consumes one.
    // Taking the larger coefficient avoids charging both maxima to one node.
    let map_node = 11 * size_of::<(String, Value)>() + 14 * size_of::<usize>();
    let per_node = typed_peak(4 * shape_owner::largest_element(), map_node.div_ceil(2));
    AllocationPlan::new(
        "maximum typed retained output",
        &[
            super::super::MAX_FRAME_BYTES,
            shape_owner::MAX_NODES * (per_node + 3 * size_of::<usize>()),
            shared_owner_bytes::<crate::ConversationUpdate>() * 2,
        ],
    )
    .map(|plan| plan.requested_bytes())
}

pub(in crate::hosted::live) struct Shape(shape_owner::Shape);

impl std::ops::Deref for Shape {
    type Target = shape_owner::Shape;
    // formal: no decision — Borrow the same lower shape.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Shape {
    // formal: blocked — Traverse the actual serializer without constructing a second value. | Serde Serialize and lower typed shape | Preserve the original shape or the fixed typed-layout refusal. | hosted::live::acp::ingress::allocation_tests::typed_shape_and_alternative_work_keep_the_original_reservations
    pub(in crate::hosted::live) fn serialized(value: &impl serde::Serialize) -> crate::Result<Self> {
        shape_owner::Shape::serialized(value).map(Self).map_err(|_| invalid())
    }

    // formal: blocked — Observe the actual borrowed JSON tree. | Serde JSON Value and lower typed shape | Preserve the original shape or the fixed typed-layout refusal. | hosted::live::acp::ingress::allocation_tests::typed_shape_and_alternative_work_keep_the_original_reservations
    pub(in crate::hosted::live) fn inspect(value: &Value) -> crate::Result<Self> {
        shape_owner::Shape::inspect(value).map(Self).map_err(|_| invalid())
    }

    // formal: blocked — Request the original complete retained allocation layout. | Platform type layout and checked allocation plan | Use all four observed terms plus both shared owner sizes. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
    pub(in crate::hosted::live) fn retained<T>(&self) -> crate::Result<usize> {
        let [strings, maps, sequences, headers] = self.0.retained_terms().map_err(|_| invalid())?;
        AllocationPlan::new("typed retained layout", &[
            strings,
            maps,
            sequences,
            headers,
            shared_owner_bytes::<T>(),
            shared_owner_bytes::<crate::ConversationUpdate>(),
        ])
            .map(|plan| plan.requested_bytes())
    }

    // formal: blocked — Request the original complete decoder overlap. | Platform type layout and checked allocation plan | Preserve all three observed terms and the fixed refusal. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
    fn working(&self) -> crate::Result<usize> {
        let terms = self.0.working_terms().map_err(|_| invalid())?;
        AllocationPlan::new("typed decode overlap", &terms)
            .map(|plan| plan.requested_bytes())
    }
}

pub(in crate::hosted::live) struct TypedAdmission {
    retained: ReservationBundle,
    _working: ReservationBundle,
}

impl TypedAdmission {
    // formal: no decision — Forward the original value and policy with zero alternative work.
    pub(in crate::hosted::live) fn new<T>(
        value: &Value,
        policy: &IngressOwnershipPolicy,
    ) -> crate::Result<Self> {
        Self::with_alternative_work::<T>(value, policy, 0, 0)
    }

    // formal: blocked — Reserve the actual retained and transformation storage before returning admission. | Ingress ledger and typed shape | Preserve the retained-first order; charge the checked larger decoder/alternative work and release both on failure. | hosted::live::acp::ingress::allocation_tests::typed_shape_and_alternative_work_keep_the_original_reservations
    pub(in crate::hosted::live) fn with_alternative_work<T>(
        value: &Value,
        policy: &IngressOwnershipPolicy,
        retained_extra: usize,
        alternative_working: usize,
    ) -> crate::Result<Self> {
        let shape = Shape::inspect(value)?;
        let retained = policy.reserve(
            IngressClass::Data,
            AllocationPlan::new("typed output", &[shape.retained::<T>()?, retained_extra])?,
        )?;
        let working = policy.reserve(
            IngressClass::Transformation,
            AllocationPlan::new(
                "typed decode or diagnostic scan",
                &[typed_peak(shape.working()?, alternative_working)],
            )?,
        )?;
        Ok(Self {
            retained,
            _working: working,
        })
    }

    // formal: blocked — Construct the value under the admitted retained scope. | Owned ingress scope | Keep the working reservation through initialization and retained storage through the returned value. | hosted::live::acp::ingress::allocation_tests::typed_shape_and_alternative_work_keep_the_original_reservations
    pub(in crate::hosted::live) fn initialize<T>(self, initialize: impl FnOnce() -> T) -> OwnedWork<T> {
        IngressWorkScope::new(self.retained).initialize_owned(initialize)
    }

    // formal: blocked — Decode the actual value while its original admission is held. | Serde deserialization and retained ingress scope | Preserve both original success and diagnostic custody. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
    pub(in crate::hosted::live) fn decode<T: serde::de::DeserializeOwned>(
        self,
        value: &Value,
    ) -> Result<OwnedWork<T>, OwnedWork<runtime_decode::Error>> {
        self.initialize(|| runtime_decode::decode(value, true))
            .transpose()
    }
}

// formal: no decision — Construct the original fixed typed-layout rejection.
fn invalid() -> crate::AdapterError {
    crate::AdapterError::Rejected(text("typed ingress layout exceeds supported bounds"))
}
