//! Correlate a native terminal with its exact original waiter before relaying it.
use super::acp_evidence as rules;
use cma_runtime_wire::prompt_identity::PromptIdentity;

/// Only the exact durable active prompt can recover across an API attachment.
/// Its result may be in the runtime backlog before initialize answers; release
/// it only once the complete handshake verifies the retained conversation.
pub struct PromptRecovery<Update, Storage> {
    expected: Option<PromptIdentity>,
    /// Prompt identity admitted by this attachment. Keep it after the local
    /// waiter disappears so a late response remains turn-scoped.
    active: Option<PromptIdentity>,
    /// Terminal identity already emitted by this attachment. Duplicate
    /// responses are harmless replays and must not create another terminal.
    completed: Option<PromptIdentity>,
    verified: bool,
    /// A terminal observed before handshake verification, paired with the
    /// exact native identity carried by that response. `completed` tracks the
    /// latest observed terminal for duplicate suppression, so it must never be
    /// consulted to label this pending result.
    outcome: Option<Update>,
    _identities: Option<Storage>,
}

impl<Update, Storage> PromptRecovery<Update, Storage> {
    // formal: blocked — Reserve the original identity slots before cloning and retain the storage until all identity fields drop. | Wire PromptIdentity and held quota | The original receipt is kept in the same owner. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn new(expected: Option<PromptIdentity>, identities: Option<Storage>) -> Self {
        Self {
            active: expected.clone(),
            expected,
            completed: None,
            verified: false,
            outcome: None,
            _identities: identities,
        }
    }

    // formal: no decision — Preserve the original recovery projection or storage operation in remember.
    pub fn remember(&mut self, prompt_id: PromptIdentity) {
        self.active = Some(prompt_id);
    }

    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn active_matches(&self, id: &str) -> bool {
        rules::active_prompt(self.active.as_ref().map(PromptIdentity::as_str), id)
    }

    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn clear_active_if(&mut self, id: &str) {
        if self.active_matches(id) {
            self.active = None;
        }
    }

    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn mark_completed(&mut self, id: &str) {
        if let Some(prompt_id) = PromptIdentity::parse(id) {
            self.clear_active_if(id);
            self.completed = Some(prompt_id);
        }
    }

    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn was_completed(&self, id: &str) -> bool {
        rules::active_prompt(self.completed.as_ref().map(PromptIdentity::as_str), id)
    }

    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn expects(&self, id: &str) -> bool {
        rules::active_prompt(self.expected.as_ref().map(PromptIdentity::as_str), id)
    }
    // formal: blocked — The attachment remains in recovery while its pending identity or captured result exists. | Owned update storage | The original receipt is kept in the same owner. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn retained(&self) -> bool {
        self.expected.is_some() || self.outcome.is_some()
    }
    // formal: no decision — Preserve the original recovery projection or storage operation in expected.
    pub fn expected(&self) -> Option<&PromptIdentity> {
        self.expected.as_ref()
    }
    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn pinned(&self, stream: bool, resume: Option<&str>, owner: &str) -> bool {
        self.expected.as_ref().is_some_and(|expected| {
            rules::prompt_restore(
                expected.as_str(),
                self.active.as_ref().map(PromptIdentity::as_str),
                stream,
                resume,
                owner,
            )
        })
    }
    /// Consume one terminal only for the exact pending native operation.
    /// No repeated response may replace an outcome captured before ownership was verified.
    // formal: blocked — active_prompt guards each change. | Native prompt identity and admitted reservation | active_prompt guards each change. Keep the original blocked result with its native identity until an exact greeting releases it once. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn capture(&mut self, id: &str, outcome: Update) -> Option<Update> {
        if !self.expects(id) {
            return None;
        }
        self.mark_completed(id);
        self.expected = None;
        if self.verified {
            Some(outcome)
        } else {
            self.outcome = Some(outcome);
            None
        }
    }
    // formal: blocked — Mark the same attachment verified, then consume the pending terminal once. | Owned update storage | The original receipt is kept in the same owner. | acp_evidence_tests::delayed_result_survives_newer_prompt_and_releases_once
    pub fn verified(&mut self) -> Option<Update> {
        self.verified = true;
        self.outcome.take()
    }
}
