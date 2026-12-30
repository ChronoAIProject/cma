//! Correlated ACP observations; requested identity alone is never native proof.
use cma_runtime_wire::agent_capacity_recovery::ConfirmedAgentState;
use cma_runtime_wire::conversation::{PromptResponse, RequestPermissionRequest};
use cma_runtime_wire::prompt_identity::PromptIdentity;
use serde_json::Value;
use std::collections::HashMap;

const MAX_TRACKED_PROMPTS: usize = 1024;

enum Admission {
    Accepted,
    Declined,
}

#[derive(Default)]
pub(in crate::bridge) struct NativeObservation {
    pub revision: u64,
    pub pending_output: bool,
    pub conversation_id: Option<String>,
    pub native_state: Option<ConfirmedAgentState>,
    pending_open: Option<(Value, Option<String>)>,
    pending_close: Option<Value>,
    uncertain: bool,
    approval: Option<(Value, Vec<String>)>,
    // The output stream owns this evidence across attachments. Never evict a
    // prompt and later treat its absence as permission to decline it.
    admissions: HashMap<PromptIdentity, Admission>,
}

impl NativeObservation {
    pub fn invalidate(&mut self) {
        tracing::debug!("native conversation observation is unconfirmed");
        self.uncertain = true;
        self.clear();
    }

    fn clear(&mut self) {
        self.conversation_id = None;
        self.native_state = None;
        self.pending_open = None;
        self.pending_close = None;
        self.approval = None;
    }

    pub fn decline_unwritten(&mut self, prompt: PromptIdentity) -> bool {
        match self.admissions.get(&prompt) {
            Some(Admission::Declined) => true,
            Some(Admission::Accepted) => false,
            None if self.uncertain || self.admissions.len() >= MAX_TRACKED_PROMPTS => false,
            None => {
                self.admissions.insert(prompt, Admission::Declined);
                true
            }
        }
    }

    pub fn input(&mut self, frame: &[u8]) -> bool {
        self.revision = self.revision.saturating_add(1);
        let Ok(value) = serde_json::from_slice::<Value>(frame) else {
            self.invalidate();
            return !self
                .admissions
                .values()
                .any(|v| matches!(v, Admission::Declined));
        };
        if value.is_array() {
            self.invalidate();
            return !self
                .admissions
                .values()
                .any(|v| matches!(v, Admission::Declined));
        }
        if value["method"] == "session/prompt" {
            if let Some(prompt) = value
                .get("id")
                .and_then(Value::as_str)
                .and_then(PromptIdentity::parse)
            {
                if matches!(self.admissions.get(&prompt), Some(Admission::Declined)) {
                    return false;
                }
                if self.admissions.len() < MAX_TRACKED_PROMPTS {
                    self.admissions.insert(prompt, Admission::Accepted);
                }
            }
        }
        self.observe_input(value);
        true
    }

    fn observe_input(&mut self, value: Value) {
        match value.get("method").and_then(Value::as_str) {
            Some(method @ ("session/load" | "session/resume" | "session/new")) => {
                // Loading does not prove that an existing or uncertain prompt
                // stopped. Once correlation is lost, a later load cannot erase it.
                if self.uncertain
                    || self.pending_open.is_some()
                    || self.pending_close.is_some()
                    || matches!(
                        self.native_state,
                        Some(
                            ConfirmedAgentState::Working { .. }
                                | ConfirmedAgentState::WaitingApproval { .. }
                        )
                    )
                {
                    self.invalidate();
                    return;
                }
                self.clear();
                let Some(id) = value.get("id").filter(|id| valid_call(id)) else {
                    self.invalidate();
                    return;
                };
                let session = if method != "session/new" {
                    let Some(session) = session(&value) else {
                        self.invalidate();
                        return;
                    };
                    Some(session.to_owned())
                } else {
                    None
                };
                self.pending_open = Some((id.clone(), session));
            }
            Some("session/prompt") => {
                let prompt = value
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(PromptIdentity::parse);
                // Overlapping or foreign prompts make the native state uncertain.
                if session(&value) != self.conversation_id.as_deref()
                    || self.conversation_id.is_none()
                    || self.native_state != Some(ConfirmedAgentState::Idle)
                {
                    self.invalidate();
                    return;
                }
                if let Some(prompt) = prompt {
                    self.native_state = Some(ConfirmedAgentState::Working {
                        prompt_id: prompt.as_str().into(),
                    });
                } else {
                    self.invalidate();
                }
            }
            Some("session/close") => {
                if !self.uncertain
                    && self.pending_open.is_none()
                    && self.pending_close.is_none()
                    && self.native_state == Some(ConfirmedAgentState::Idle)
                    && session(&value) == self.conversation_id.as_deref()
                {
                    if let Some(id) = value.get("id").filter(|id| valid_call(id)) {
                        self.clear();
                        self.pending_close = Some(id.clone());
                        return;
                    }
                }
                self.invalidate();
            }
            Some("session/cancel") => {
                // A notification requests cancellation. Only the matching
                // prompt result below confirms that the task has ended.
                if value.get("id").is_some()
                    || session(&value).is_none()
                    || session(&value) != self.conversation_id.as_deref()
                    || !matches!(
                        self.native_state,
                        Some(
                            ConfirmedAgentState::Working { .. }
                                | ConfirmedAgentState::WaitingApproval { .. }
                        )
                    )
                {
                    self.invalidate();
                }
            }
            None => self.answer_permission(&value),
            _ => {}
        }
    }

    pub fn output(&mut self, frame: &[u8]) {
        self.revision = self.revision.saturating_add(1);
        let Ok(value) = serde_json::from_slice::<Value>(frame) else {
            self.invalidate();
            return;
        };
        if value.get("method").is_some() {
            if value["method"] == "session/request_permission" {
                self.permission(&value);
            }
            return;
        }
        if self
            .pending_open
            .as_ref()
            .is_some_and(|(id, _)| value.get("id") == Some(id))
        {
            let (_, requested) = self.pending_open.take().expect("correlated open");
            let result = value.get("result").filter(|result| result.is_object());
            if value.get("error").is_some()
                || result.is_none()
                || value
                    .pointer("/result/sessionId")
                    .is_some_and(|id| !id.is_string())
            {
                self.invalidate();
                return;
            }
            let returned = value.pointer("/result/sessionId").and_then(Value::as_str);
            let confirmed = match (requested, returned) {
                (Some(requested), None) => Some(requested),
                (Some(requested), Some(returned)) if requested == returned => Some(requested),
                (None, Some(returned)) if !returned.is_empty() => Some(returned.to_owned()),
                _ => None,
            };
            if let Some(confirmed) = confirmed {
                self.native_state = Some(ConfirmedAgentState::Idle);
                self.conversation_id = Some(confirmed);
            } else {
                self.invalidate();
            }
            return;
        }
        if self
            .pending_close
            .as_ref()
            .is_some_and(|id| value.get("id") == Some(id))
        {
            self.pending_close = None;
            if value.get("error").is_some()
                || value.get("result").is_none_or(|result| !result.is_object())
            {
                self.invalidate();
            }
            return;
        }
        let prompt = match &self.native_state {
            Some(
                ConfirmedAgentState::Working { prompt_id }
                | ConfirmedAgentState::WaitingApproval { prompt_id, .. },
            ) => prompt_id,
            _ => return,
        };
        if value.get("id").and_then(Value::as_str) != Some(prompt.as_str()) {
            return;
        }
        // Errors and malformed terminal results cannot establish native idleness.
        let terminal = value.get("error").is_none()
            && value.get("result").is_some_and(|result| {
                serde_json::from_value::<PromptResponse>(result.clone()).is_ok()
            });
        if terminal {
            self.native_state = Some(ConfirmedAgentState::Idle);
            self.approval = None;
        } else {
            self.invalidate();
        }
    }

    fn permission(&mut self, value: &Value) {
        let parsed = value
            .get("params")
            .cloned()
            .and_then(|params| serde_json::from_value::<RequestPermissionRequest>(params).ok());
        let Some(request) = parsed else {
            self.invalidate();
            return;
        };
        let Some(call) = value.get("id").filter(|id| valid_call(id)) else {
            self.invalidate();
            return;
        };
        if self.conversation_id.as_deref() != Some(request.session_id.0.as_ref()) {
            self.invalidate();
            return;
        }
        let Some(approval_id) =
            cma_runtime_wire::hosted::acp_inbound::observed_permission_id(&request, call)
        else {
            self.invalidate();
            return;
        };
        let prompt_id = match &self.native_state {
            Some(ConfirmedAgentState::Working { prompt_id }) => prompt_id.clone(),
            Some(ConfirmedAgentState::WaitingApproval {
                prompt_id,
                approval_id: current,
            }) if current == &approval_id => prompt_id.clone(),
            _ => {
                self.invalidate();
                return;
            }
        };
        self.approval = Some((
            call.clone(),
            request
                .options
                .iter()
                .map(|option| option.option_id.0.to_string())
                .collect(),
        ));
        self.native_state = Some(ConfirmedAgentState::WaitingApproval {
            prompt_id,
            approval_id,
        });
    }

    fn answer_permission(&mut self, value: &Value) {
        let Some((call, options)) = &self.approval else {
            return;
        };
        if value.get("id") != Some(call) {
            return;
        }
        let valid = value.get("error").is_none()
            && match value
                .pointer("/result/outcome/outcome")
                .and_then(Value::as_str)
            {
                Some("cancelled") => true,
                Some("selected") => value
                    .pointer("/result/outcome/optionId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| options.iter().any(|option| option == id)),
                _ => false,
            };
        self.native_state = match self.native_state.take() {
            Some(ConfirmedAgentState::WaitingApproval { prompt_id, .. }) if valid => {
                Some(ConfirmedAgentState::Working { prompt_id })
            }
            _ => None,
        };
        self.approval = None;
        if self.native_state.is_none() {
            self.invalidate();
        }
    }
}

fn valid_call(value: &Value) -> bool {
    matches!(value, Value::String(_) | Value::Number(_))
}

fn session(value: &Value) -> Option<&str> {
    value
        .pointer("/params/sessionId")
        .and_then(Value::as_str)
        .filter(|id| valid_conversation_id(id))
}

pub(super) fn valid_conversation_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 1_024 && !id.chars().any(char::is_control)
}

#[cfg(test)]
#[path = "bridge_native_state_tests.rs"]
mod tests;
