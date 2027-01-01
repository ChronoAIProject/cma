//! Reserve selected sign-in strings before copying them out of an admitted frame.

use std::sync::{Arc, OnceLock};

use serde_json::Value;
use cma_sandbox_adapter::hosted_sign_in;
use cma_sandbox_adapter::hosted_sign_in_policy::SignInFields;
use tokio::sync::Semaphore;

use crate::ingress_budget::{IngressBudget, IngressReservation};
use crate::{AdapterError, ConversationUpdate, RuntimeOutputUpdate};

const PROCESS_BYTES: usize = 8 * 1024 * 1024;
// Separate Arcs hold the effect and reservation, each with two counters. Count
// their explicit layouts too; allocator metadata and OS overhead remain separate.
const ENVELOPE_BYTES: usize = RuntimeOutputUpdate::ACCOUNTED_STORAGE_BYTES;

pub(super) struct Fields<'a>(SignInFields<'a>);

impl<'a> Fields<'a> {
    // formal: blocked — Read the original borrowed fields through the Adapter. | Serde JSON and cross-crate projection | Apply the proved sign-in field rule to the actual params. | selected_fields_preserve_legacy_precedence_and_invalid_input
    pub(super) fn read(params: Option<&'a Value>) -> Option<Self> {
        hosted_sign_in::read(params).map(Self)
    }

    // formal: blocked — Apply the original allocation base and preserve the capacity error. | Layer 3 AdapterError | Call checked storage sizing on the exact selected strings. | maximal_notice_allocation_fits_its_reservation_through_the_final_clone
    fn weight(&self) -> crate::Result<usize> {
        hosted_sign_in::weight(&self.0, ENVELOPE_BYTES).ok_or_else(capacity)
    }

    // formal: blocked — Materialize the actual fields into the original owned effect. | Layer 3 conversation and owned strings | Preserve the exact selection described by hosted_sign_in_fields_rule. | selected_fields_preserve_legacy_precedence_and_invalid_input
    pub(super) fn owned(&self) -> ConversationUpdate {
        ConversationUpdate::SignInRequired {
            url: self.0.url.to_owned(),
            code: self.0.code.map(str::to_owned),
            message: self.0.message.map(str::to_owned),
        }
    }
}

pub(super) struct Admission(IngressReservation);

impl Admission {
    // formal: blocked — Wrap the original effect and held allocation. | RuntimeOutputUpdate and IngressReservation | Transfer the same stored update with its existing reservation. | maximal_notice_allocation_fits_its_reservation_through_the_final_clone
    pub(super) fn wrap(self, update: ConversationUpdate) -> ConversationUpdate {
        ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::accounted(update, self.0))
    }
}

// formal: blocked — Reuse the original process-wide notice allowance. | Tokio Semaphore and OnceLock | Preserve the same single initialized pool. | hosted::sign_in_retention::tests::isolated_sign_in_process_pool_shares_the_original_eight_mib_allowance
pub(super) fn process_pool() -> Arc<Semaphore> {
    static POOL: OnceLock<Arc<Semaphore>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
        .clone()
}

// formal: blocked — Reserve the original notice allowance before any string copies. | Tokio Semaphore and IngressReservation | Apply the checked sign-in frame and weight before acquiring the same reservation. | local_and_shared_refusal_roll_back_before_string_copies
pub(super) fn admit(
    frame: &Value,
    pool: &Arc<Semaphore>,
    aggregate: Option<&IngressBudget>,
) -> crate::Result<Option<Admission>> {
    let Some(fields) = hosted_sign_in::from_frame(frame).map(Fields) else {
        return Ok(None);
    };
    let storage =
        IngressReservation::try_acquire(pool, aggregate, fields.weight()?).ok_or_else(capacity)?;
    Ok(Some(Admission(storage)))
}

// formal: no decision — Construct the original exact capacity error.
fn capacity() -> AdapterError {
    AdapterError::AtCapacity("runtime sign-in notice storage capacity exhausted".into())
}

#[cfg(test)]
#[path = "sign_in_retention_tests.rs"]
mod tests;
