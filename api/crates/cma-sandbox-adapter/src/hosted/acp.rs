//! Buffer legacy startup notices, then deliver only the exact declared conversation.
use super::acp_evidence::route_session;
const STARTUP_UPDATE_LIMIT: usize = 256;

pub struct ConversationState<U, P, Storage> {
    pub active: Option<String>,
    pub startup: Vec<(String, U)>,
    startup_lost: u64,
    pub deferred_permission: Option<P>,
    active_storage: Option<Storage>,
}

impl<U, P, Storage> Default for ConversationState<U, P, Storage> {
    // formal: no decision — Preserve the original acp projection or storage operation in default.
    fn default() -> Self {
        Self {
            active: None,
            startup: Vec::new(),
            startup_lost: 0,
            deferred_permission: None,
            active_storage: None,
        }
    }
}

pub enum Delivery<U> {
    Send(U),
    Foreign,
    Pending,
    Unowned,
}

impl<U, P, Storage> ConversationState<U, P, Storage> {
    // formal: blocked — ConversationState::dispatch and route_session keep foreign data out of the active receiver, including bounded startup. | Session IDs and startup queue under the existing mutex | ConversationState::dispatch and route_session keep foreign data out of the active receiver, including bounded startup. | acp_evidence_tests::session_monotonicity_and_initial_delivery
    pub fn activate(&mut self, session: &str, storage: Option<Storage>) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|previous| !route_session(previous, session))
        {
            return false;
        }
        self.active = Some(session.to_owned());
        self.active_storage = storage;
        true
    }
    // formal: no decision — Preserve the original acp projection or storage operation in take_losses.
    pub fn take_losses(&mut self) -> u64 {
        std::mem::take(&mut self.startup_lost)
    }
    // formal: no decision — Preserve the original acp projection or storage operation in losses.
    pub fn losses(&self) -> u64 {
        self.startup_lost
    }
    // formal: blocked — ConversationState::dispatch and route_session keep foreign data out of the active receiver, including bounded startup. | Session IDs and startup queue under the existing mutex | ConversationState::dispatch and route_session keep foreign data out of the active receiver, including bounded startup. | acp_evidence_tests::session_monotonicity_and_initial_delivery
    pub fn dispatch(&mut self, session: &str, update: U, bounded: bool) -> Delivery<U> {
        match self.active.as_deref() {
            Some(value) if route_session(value, session) => Delivery::Send(update),
            Some(_) => Delivery::Foreign,
            None if bounded => Delivery::Unowned,
            None => {
                if self.startup.len() < STARTUP_UPDATE_LIMIT {
                    self.startup.push((session.to_owned(), update));
                } else {
                    self.startup_lost = self.startup_lost.saturating_add(1);
                }
                Delivery::Pending
            }
        }
    }
}
