//! Admit one parsed JSON tree and retain its original reservation through RPC consumers.
use super::{output_json_budget, retained_json_policy::*};
use serde_json::Value;
use std::{borrow::Borrow, fmt, ops::Deref, sync::Arc};
use tokio::sync::Semaphore;

/// The real reservation owner remains the caller's concrete ingress type.
pub trait JsonAdmissionPort {
    type Budget;
    type Reservation;
    type Error;
    fn reserve(pool: &Arc<Semaphore>, aggregate: Option<&Self::Budget>, bytes: usize)
        -> Result<Self::Reservation, Self::Error>;
    fn capacity() -> Self::Error;
    fn refusal(refusal: output_json_budget::Refusal) -> Self::Error;
}

pub struct JsonAdmission<R> {
    pub tree: R,
    _scratch: R,
}

// formal: blocked — Admit borrowed parse scratch, inspect the actual input, then admit its complete tree. | Serde JSON parser and typed reservation port | Keep the original byte, node and checked size decisions and acquire both owners before decode. | hosted::retained_json::tests::scratch_tree_shape_and_private_key_refusals_release_every_reservation
pub fn reserve_json_tree<A: JsonAdmissionPort>(
    payload: &[u8],
    scratch_pool: &Arc<Semaphore>,
    scratch_aggregate: Option<&A::Budget>,
    tree_pool: &Arc<Semaphore>,
    aggregate: Option<&A::Budget>,
) -> Result<JsonAdmission<A::Reservation>, A::Error> {
    if !retained_json_payload_allowed(payload.len()) {
        return Err(A::refusal(output_json_budget::Refusal::Bytes));
    }
    let scratch = A::reserve(scratch_pool, scratch_aggregate,
        retained_json_scratch(payload.len()).ok_or_else(A::capacity)?)?;
    let shape = output_json_budget::inspect(payload).map_err(A::refusal)?;
    let tree = A::reserve(tree_pool, aggregate,
        retained_json_tree(payload.len(), shape.nodes).ok_or_else(A::capacity)?)?;
    Ok(JsonAdmission { tree, _scratch: scratch })
}

// formal: blocked — Decode the original inspected payload while its complete reservation is held by the caller. | Serde JSON | Return the original typed invalid JSON refusal. | hosted::retained_json::tests::scratch_tree_shape_and_private_key_refusals_release_every_reservation
pub fn decode(payload: &[u8]) -> Result<Value, output_json_budget::Refusal> {
    serde_json::from_slice(payload).map_err(|_| output_json_budget::Refusal::InvalidJson)
}

#[derive(Clone)]
struct JsonOwner<R> {
    // Field order is intentional: free the final tree Arc before releasing its reservation.
    value: Arc<Value>,
    _storage: R,
}

#[derive(Clone)]
enum Storage<R, A> {
    Legacy(Value),
    Accounted(JsonOwner<R>),
    Admitted(A),
}

/// Immutable JSON never leaves its original accounted or admitted owner.
#[derive(Clone)]
pub struct JsonFrame<R, A, U, T, D> {
    storage: Storage<R, A>,
    result: bool,
    prepared_update: Option<U>,
    prepared_terminal: Option<T>,
    delivery_storage: Option<D>,
}

impl<R, A, U, T, D> JsonFrame<R, A, U, T, D> {
    // formal: no decision — Build the original accounted JSON owner in its original field order.
    pub fn accounted(value: Value, custody: impl FnOnce() -> R) -> Self {
        Self {
            storage: Storage::Accounted(JsonOwner {
                value: Arc::new(value),
                _storage: custody(),
            }),
            result: false,
            prepared_update: None,
            prepared_terminal: None,
            delivery_storage: None,
        }
    }

    // formal: no decision — Preserve the original admitted value and initial fields.
    pub fn admitted(value: A) -> Self {
        Self { storage: Storage::Admitted(value), ..Self::legacy(Value::Null) }
    }

    // formal: no decision — Keep the original unaccounted legacy JSON value.
    pub fn legacy(value: Value) -> Self {
        Self {
            storage: Storage::Legacy(value),
            result: false,
            prepared_update: None,
            prepared_terminal: None,
            delivery_storage: None,
        }
    }

    // formal: no decision — Attach the original prepared update.
    pub fn with_prepared_update(mut self, update: Option<U>) -> Self {
        self.prepared_update = update;
        self
    }

    // formal: no decision — Clone the original prepared update custody.
    pub fn prepared_update(&self) -> Option<U> where U: Clone {
        self.prepared_update.clone()
    }

    // formal: no decision — Attach the original prepared terminal custody.
    pub fn with_prepared_terminal(mut self, terminal: Option<T>) -> Self {
        self.prepared_terminal = terminal;
        self
    }

    // formal: no decision — Clone the original prepared terminal custody.
    pub fn prepared_terminal(&self) -> Option<T> where T: Clone {
        self.prepared_terminal.clone()
    }

    // formal: no decision — Attach the original delivery storage before publication.
    pub fn with_delivery_storage(mut self, storage: D) -> Self {
        self.delivery_storage = Some(storage);
        self
    }

    // formal: no decision — Borrow the original held delivery storage.
    pub fn delivery_storage(&self) -> Option<&D> {
        self.delivery_storage.as_ref()
    }

    // formal: core — Share only the original accounted or admitted JSON without cloning a legacy tree. | hosted::retained_json_policy::retained_json_shareable
    pub fn shared(&self) -> Option<Self> where R: Clone, A: Clone, U: Clone, T: Clone, D: Clone {
        if retained_json_shareable(matches!(&self.storage, Storage::Legacy(_))) {
            Some(self.clone())
        } else {
            None
        }
    }

    // formal: blocked — Keep the exact owner on retained result views and preserve legacy value semantics. | Serde JSON Value and retained owner | Return the actual result field or null and retain every original owned field for accounted/admitted views. | hosted::retained_json::tests::result_error_and_missing_result_keep_legacy_semantics
    pub fn into_result(self) -> Self {
        match self.storage {
            Storage::Legacy(value) => {
                Self::legacy(retained_json_visible(true, &value, value.get("result"), &Value::Null).clone())
            }
            storage => Self {
                storage,
                result: true,
                prepared_update: self.prepared_update,
                prepared_terminal: self.prepared_terminal,
                delivery_storage: self.delivery_storage,
            },
        }
    }

    /// The original deallocation fixture observes only the held reservation; the
    /// lower caller never returns a separate owning reference.
    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Borrow the accounted reservation for the original drop-order fixture.
    pub fn accounted_reservation(&self) -> Option<&R> {
        match &self.storage {
            Storage::Accounted(owner) => Some(&owner._storage),
            _ => None,
        }
    }
}

impl<R, A: Deref<Target=Value>, U, T, D> Deref for JsonFrame<R,A,U,T,D> {
    type Target = Value;

    // formal: core — Borrow the original retained root or exact result view, with the original null default. | hosted::retained_json_policy::retained_json_visible
    fn deref(&self) -> &Value {
        let value = match &self.storage {
            Storage::Legacy(value) => value,
            Storage::Accounted(owner) => &owner.value,
            Storage::Admitted(owner) => owner,
        };
        let field = if self.result { value.get("result") } else { None };
        retained_json_visible(self.result, value, field, &Value::Null)
    }
}

impl<R, A: Deref<Target=Value>, U, T, D> Borrow<Value> for JsonFrame<R,A,U,T,D> {
    // formal: no decision — Borrow the same original JSON view.
    fn borrow(&self) -> &Value {
        self
    }
}

impl<R, A: Deref<Target=Value>, U, T, D> fmt::Debug for JsonFrame<R,A,U,T,D> {
    // formal: no decision — Forward formatting to the same borrowed view.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.deref().fmt(formatter)
    }
}
