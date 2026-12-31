use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{AgentContent, AgentInput, AgentInputOrder, ExternalEventContext};
use crate::sandbox::task_acceptance::TaskAcceptanceIntent;
use crate::sandbox::{AgentApprovalDecision, AgentOperationKind};

/// Client-supplied intent only. No authority fields can be deserialized here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentCommand {
    Message {
        input: AgentInput,
        #[serde(default)]
        order: AgentInputOrder,
        #[serde(default)]
        metadata: BTreeMap<String, String>,
    },
    Steer {
        input: AgentInput,
    },
    Interrupt,
    AnswerApproval {
        approval_id: String,
        decision: AgentApprovalDecision,
    },
}

impl AgentCommand {
    pub fn message(text: impl Into<String>) -> Self {
        Self::Message {
            input: AgentInput::text(text),
            order: AgentInputOrder::Append,
            metadata: BTreeMap::new(),
        }
    }

    pub const fn kind(&self) -> AgentOperationKind {
        match self {
            Self::Message { .. } => AgentOperationKind::SendMessage,
            Self::Steer { .. } => AgentOperationKind::Steer,
            Self::Interrupt => AgentOperationKind::Interrupt,
            Self::AnswerApproval { .. } => AgentOperationKind::AnswerApproval,
        }
    }

    pub fn task_acceptance(&self) -> Option<&TaskAcceptanceIntent> {
        match self {
            Self::Message { input, .. } => input.task_acceptance.as_ref(),
            _ => None,
        }
    }

    pub fn external_event_mut(&mut self) -> Option<&mut ExternalEventContext> {
        let input = match self {
            Self::Message { input, .. } | Self::Steer { input } => input,
            _ => return None,
        };
        input.content.iter_mut().find_map(|item| match item {
            AgentContent::ExternalEvent { context } => Some(context),
            _ => None,
        })
    }
    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        match self {
            Self::Message { input, .. } | Self::Steer { input } => input.external_event(),
            _ => None,
        }
    }
}
