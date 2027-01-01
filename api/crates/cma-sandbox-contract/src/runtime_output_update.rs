//! Immutable ownership of a retained frame's decoded domain effect.

use std::{fmt, ops::Deref, sync::Arc};

use crate::{ingress_budget::custody::SharedCustody, ConversationUpdate};

/// The transport selects shared ownership; disabled transports retain legacy cloning.
/// The payload cannot be mutated or extracted independently of its owning envelope.
#[derive(Clone)]
pub struct RuntimeOutputUpdate(Storage);

#[derive(Clone)]
enum Storage {
    Owned(Box<ConversationUpdate>),
    Shared(Arc<ConversationUpdate>),
    Admitted(crate::ingress_budget::SharedOwned<ConversationUpdate>),
    // Drop the final value allocation before returning its reservation.
    Accounted {
        value: Arc<ConversationUpdate>,
        _storage: SharedCustody<crate::ingress_budget::IngressReservation>,
    },
}

impl RuntimeOutputUpdate {
    // Effect and reservation use separate Arcs, each with two counters. This
    // covers their explicit layouts, excluding allocator/OS overhead.
    pub const ACCOUNTED_STORAGE_BYTES: usize = size_of::<ConversationUpdate>()
        + size_of::<crate::ingress_budget::IngressReservation>()
        + 4 * size_of::<usize>();

    pub fn new(update: ConversationUpdate, shared: bool) -> Self {
        Self(if shared {
            Storage::Shared(Arc::new(update))
        } else {
            Storage::Owned(Box::new(update))
        })
    }

    pub fn is_shared(&self) -> bool {
        matches!(
            self.0,
            Storage::Shared(_) | Storage::Admitted(_) | Storage::Accounted { .. }
        )
    }

    // formal: no decision — Retain the supplied payload and its existing admission.
    pub fn from_admitted(update: crate::ingress_budget::SharedOwned<ConversationUpdate>) -> Self {
        Self(Storage::Admitted(update))
    }

    // formal: no decision — Store the original payload and component reservation in their existing Arcs.
    pub fn accounted(
        update: ConversationUpdate,
        storage: crate::ingress_budget::IngressReservation,
    ) -> Self {
        Self(Storage::Accounted {
            value: Arc::new(update),
            _storage: SharedCustody::new(storage),
        })
    }
}

impl From<Box<ConversationUpdate>> for RuntimeOutputUpdate {
    // formal: no decision — Retain the supplied box without reallocating its payload.
    fn from(update: Box<ConversationUpdate>) -> Self {
        Self(Storage::Owned(update))
    }
}

impl Deref for RuntimeOutputUpdate {
    type Target = ConversationUpdate;

    fn deref(&self) -> &Self::Target {
        match &self.0 {
            Storage::Owned(update) => update,
            Storage::Shared(update) => update,
            Storage::Admitted(update) => update,
            Storage::Accounted { value, .. } => value,
        }
    }
}

impl fmt::Debug for RuntimeOutputUpdate {
    // formal: no decision — Forward the borrowed original update to its formatter.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.deref().fmt(formatter)
    }
}

#[cfg(test)]
#[path = "runtime_output_update_tests.rs"]
mod tests;
