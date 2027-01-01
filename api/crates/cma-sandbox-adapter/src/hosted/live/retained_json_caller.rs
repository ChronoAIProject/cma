//! Admit one parsed JSON tree and retain its reservation through RPC consumers.

use crate::ingress_budget::diagnostic::text;
use std::{
    sync::{Arc, OnceLock},
};

use crate::ingress_budget::{custody::SharedCustody, IngressBudget, IngressReservation};
use serde_json::Value;
use tokio::sync::Semaphore;

use super::output_json_budget;
use crate::hosted_retained_json as owner;
use crate::hosted_retained_json_policy::{
    retained_json_nodes, retained_json_payload_allowed, retained_json_preparation,
    retained_json_scratch, retained_json_string, JsonPreparation,
};
#[cfg(test)]
use crate::hosted_retained_json_policy::retained_json_tree;
use crate::AdapterError;

const TREE_BYTES: usize = 32 * 1024 * 1024;
const SCRATCH_BYTES: usize = 13 * 1024 * 1024;
#[cfg(test)]
const FIXED_ALLOWANCE: usize = 1024;

#[derive(Clone)]
pub(super) struct JsonPools {
    trees: Arc<Semaphore>,
    scratch: Arc<Semaphore>,
    aggregate: Option<IngressBudget>,
    scratch_aggregate: Option<IngressBudget>,
    sign_ins: Arc<Semaphore>,
    observations: Arc<Semaphore>,
}

impl JsonPools {
    // formal: blocked — Reuse one process-local pair of JSON pools with their original limits. | OnceLock and Tokio semaphore | Initialize once and clone the same original owners. | hosted::live::retained_json::tests::isolated_process_json_pools_keep_the_original_allowances
    pub(super) fn process() -> Self {
        static POOLS: OnceLock<JsonPools> = OnceLock::new();
        POOLS
            .get_or_init(|| Self::new(TREE_BYTES, SCRATCH_BYTES))
            .clone()
    }

    // formal: blocked — Construct the original pool owners with their supplied limits and repeated process observers. | Tokio semaphores and shared Arc | Use the original tree and scratch allowances and retain the shared sign-in and observation pools. | hosted::live::retained_json::tests::isolated_process_json_pools_keep_the_original_allowances
    pub(super) fn new(trees: usize, scratch: usize) -> Self {
        Self {
            trees: Arc::new(Semaphore::new(trees)),
            scratch: Arc::new(Semaphore::new(scratch)),
            aggregate: None,
            scratch_aggregate: None,
            sign_ins: super::sign_in_retention::process_pool(),
            observations: super::observation_retention::process_pool(),
        }
    }

    // formal: no decision — Retain the same aggregate for scratch and tree storage.
    pub(super) fn with_aggregate(mut self, aggregate: Option<IngressBudget>) -> Self {
        self.scratch_aggregate = aggregate.clone();
        self.aggregate = aggregate;
        self
    }

    // formal: no decision — Take the original Data and Transformation budgets from the supplied policy.
    pub(super) fn with_ownership(
        mut self,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Self {
        self.aggregate = Some(policy.budget(crate::ingress_budget::IngressClass::Data));
        self.scratch_aggregate =
            Some(policy.budget(crate::ingress_budget::IngressClass::Transformation));
        self
    }

    // formal: no decision — Forward the original sign-in frame and both held owners.
    pub(super) fn admit_sign_in(
        &self,
        frame: &Value,
    ) -> crate::Result<Option<super::sign_in_retention::Admission>> {
        super::sign_in_retention::admit(frame, &self.sign_ins, self.aggregate.as_ref())
    }

    // formal: no decision — Forward the original observation frame and both held owners.
    pub(super) fn admit_observation(
        &self,
        frame: &Value,
    ) -> crate::Result<Option<crate::RuntimeOutputUpdate>> {
        super::observation_retention::admit(frame, &self.observations, self.aggregate.as_ref())
    }

    // formal: blocked — Reserve the original parse scratch and retained tree before decoding. | Counted semaphore admission | Supply the original payload and reservation owners to the same checked tree admission. | hosted::live::retained_json::tests::scratch_tree_shape_and_private_key_refusals_release_every_reservation
    pub(super) fn admit(&self, payload: &[u8]) -> crate::Result<JsonAdmission> {
        owner::reserve_json_tree::<AdmissionPort>(payload, &self.scratch, self.scratch_aggregate.as_ref(),
            &self.trees, self.aggregate.as_ref())
    }

    // formal: blocked — Hold the admitted tree owner through the original decode and shared frame. | Serde JSON and counted Arc | Take the original admission and pass the same reservation to the accounted frame. | hosted::live::retained_json::allocation_tests::isolated_accounted_json_deallocation_contract
    pub(super) fn decode(&self, payload: &[u8]) -> crate::Result<JsonFrame> {
        let admission = self.admit(payload)?;
        let value = owner::decode(payload).map_err(output_json_budget::adapter_error)?;
        Ok(JsonFrame(owner::JsonFrame::accounted(value, || SharedCustody::new(admission.tree))))
    }
}

type JsonAdmission = owner::JsonAdmission<IngressReservation>;

struct AdmissionPort;
impl owner::JsonAdmissionPort for AdmissionPort {
    type Budget = IngressBudget;
    type Reservation = IngressReservation;
    type Error = AdapterError;

    // formal: no decision — Forward the original pool, aggregate and requested bytes.
    fn reserve(pool: &Arc<Semaphore>, aggregate: Option<&IngressBudget>, bytes: usize) -> crate::Result<IngressReservation> {
        acquire(pool, aggregate, bytes)
    }

    // formal: no decision — Return the original fixed capacity diagnostic.
    fn capacity() -> AdapterError { capacity() }
    // formal: no decision — Use the original typed JSON refusal conversion.
    fn refusal(refusal: output_json_budget::Refusal) -> AdapterError {
        output_json_budget::adapter_error(refusal)
    }
}

// formal: core — Use the checked original scratch size before admission. | hosted_retained_json_policy::retained_json_scratch
#[cfg(test)]
fn scratch_allowance(bytes: usize) -> crate::Result<usize> {
    retained_json_scratch(bytes).ok_or_else(capacity)
}

// formal: core — Use the checked original retained tree size before admission. | hosted_retained_json_policy::retained_json_tree
#[cfg(test)]
fn tree_allowance(bytes: usize, nodes: usize) -> crate::Result<usize> {
    retained_json_tree(bytes, nodes).ok_or_else(capacity)
}

// formal: blocked — Admit the actual requested bytes against the original local and optional aggregate pools. | Tokio semaphore and counted ingress | Keep the original complete reservation or the fixed capacity error. | hosted::live::retained_json::tests::aggregate_refusal_rolls_back_scratch_and_projection_retains_global_charge
fn acquire(
    pool: &Arc<Semaphore>,
    aggregate: Option<&IngressBudget>,
    bytes: usize,
) -> crate::Result<IngressReservation> {
    IngressReservation::try_acquire(pool, aggregate, bytes).ok_or_else(capacity)
}

// formal: no decision — Construct the fixed retained JSON capacity refusal.
fn capacity() -> AdapterError {
    AdapterError::AtCapacity(text("retained JSON storage capacity exhausted"))
}

type OwnedJson = owner::JsonFrame<
    SharedCustody<IngressReservation>,
    crate::ingress_budget::SharedOwned<Value>,
    super::acp::ingress::PreparedUpdate,
    crate::RuntimeOutputUpdate,
    crate::ingress_budget::IngressWorkScope,
>;

#[repr(transparent)]
#[derive(Clone)]
pub(super) struct JsonFrame(OwnedJson);

impl std::fmt::Debug for JsonFrame {
    // formal: no decision — Format the existing borrowed JSON view.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, formatter)
    }
}

impl std::ops::Deref for JsonFrame {
    type Target = Value;
    // formal: no decision — Borrow the original retained view.
    fn deref(&self) -> &Value { &self.0 }
}
impl std::borrow::Borrow<Value> for JsonFrame {
    // formal: no decision — Borrow the original retained view.
    fn borrow(&self) -> &Value { self }
}

impl JsonFrame {
    /// Decode an owned source response without creating another set of local
    /// pools. Use the same borrowed preflight and layout bound as socket JSON.
    // formal: blocked — Admit the actual source scratch and tree before decoding into its original owned frame. | Serde JSON and counted allocation | Check the received payload size and parser nodes, and keep the same checked allowance through ownership. | hosted::live::retained_json::source_tests::isolated_source_decode_keeps_the_tree_after_raw_output_and_scratch_drop
    pub(in crate::hosted::live) fn decode_admitted(
        payload: &[u8],
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<Self, crate::ingress_budget::AdmittedError> {
        use crate::ingress_budget::{AdmissionRefusal, AllocationPlan, IngressClass};
        let invalid = || AdmissionRefusal::InvalidPlan {
            phase: "admitted source JSON",
        };
        if !retained_json_payload_allowed(payload.len()) {
            return Err(invalid().into());
        }
        let _scratch = policy.admit(
            IngressClass::Transformation,
            AllocationPlan::checked(
                "source JSON scratch",
                &[retained_json_scratch(payload.len()).ok_or_else(invalid)?],
            )?,
        )?;
        let shape = output_json_budget::inspect(payload).map_err(|_| invalid())?;
        let tree = policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "source JSON tree",
                &[
                    retained_json_string(payload.len()).ok_or_else(invalid)?,
                    retained_json_nodes(shape.nodes).ok_or_else(invalid)?,
                ],
            )?,
        )?;
        tree.try_initialize_static(|| serde_json::from_slice(payload).map_err(|_| invalid()))
            .map(Self::admitted)
            .map_err(Into::into)
    }

    // formal: blocked — Prepare the actual RPC parameters with the original optional counted storage. | Serde serialization and counted allocation | Use retained_json_preparation to select the original reservation or legacy path and retain the original refusal. | hosted::live::retained_json::tests::prepared_projection_keeps_custody_and_serialization_failure_rolls_back
    pub(super) fn prepare(
        params: &impl serde::Serialize,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<Self> {
        let storage = super::acp::ingress::identity::json_storage(policy, params)?;
        let build = || {
            serde_json::to_value(params).map_err(|_| {
                crate::ingress_budget::AdmissionRefusal::InvalidPlan {
                    phase: "outgoing JSON preparation",
                }
            })
        };
        let prepared = match retained_json_preparation(storage) {
            JsonPreparation::Admitted(storage) => storage.try_initialize_static(build).map(Self::admitted),
            JsonPreparation::Legacy => build().map(Self::legacy),
        };
        prepared
            .map_err(|_| AdapterError::Rejected(text("runtime parameters could not be prepared")))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn admitted(value: crate::ingress_budget::SharedOwned<Value>) -> Self {
        Self(owner::JsonFrame::admitted(value))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn legacy(value: Value) -> Self {
        Self(owner::JsonFrame::legacy(value))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn with_prepared_update(self, update: Option<super::acp::ingress::PreparedUpdate>) -> Self {
        Self(self.0.with_prepared_update(update))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn prepared_update(&self) -> Option<super::acp::ingress::PreparedUpdate> {
        self.0.prepared_update()
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn with_prepared_terminal(self, terminal: Option<crate::RuntimeOutputUpdate>) -> Self {
        Self(self.0.with_prepared_terminal(terminal))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn prepared_terminal(&self) -> Option<crate::RuntimeOutputUpdate> {
        self.0.prepared_terminal()
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn with_delivery_storage(self, storage: crate::ingress_budget::IngressWorkScope) -> Self {
        Self(self.0.with_delivery_storage(storage))
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn delivery_storage(&self) -> Option<&crate::ingress_budget::IngressWorkScope> {
        self.0.delivery_storage()
    }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn shared(&self) -> Option<Self> { self.0.shared().map(Self) }

    // formal: no decision — Preserve the original value, frame view or custody through its owner.
    pub(super) fn into_result(self) -> Self { Self(self.0.into_result()) }
}

#[cfg(test)]
impl JsonPools {
    pub(super) fn with_observation_pool(mut self, pool: Arc<Semaphore>) -> Self {
        self.observations = pool;
        self
    }

    pub(super) fn with_sign_in_pool(mut self, pool: Arc<Semaphore>) -> Self {
        self.sign_ins = pool;
        self
    }

    pub(super) fn available(&self) -> (usize, usize) {
        (
            self.trees.available_permits(),
            self.scratch.available_permits(),
        )
    }
}

#[cfg(test)]
#[path = "retained_json_allocation_tests.rs"]
mod allocation_tests;
#[cfg(test)]
#[path = "retained_json_source_tests.rs"]
mod source_tests;
#[cfg(test)]
#[path = "retained_json_tests.rs"]
mod tests;
