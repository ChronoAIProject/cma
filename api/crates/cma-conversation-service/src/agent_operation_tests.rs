mod preferences_tests;
mod settings_tests;

use std::sync::{atomic::Ordering, Arc};

use layer2_core::sandbox::{
    agent_operation_test_support::*, store::{AgentLogStore, AgentStore, InMemorySandboxStore},
    AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationError,
    AgentPreferencesUpdate, AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeInputSender,
    AgentRuntimeRegistry, AgentRuntimeTarget, AgentSettings, AgentStatus, AgentWorkAuthority,
    AgentWorkLease, QueuedAgentMessage,
};
use layer3_adapter::ConversationInput;

use crate::AgentOperationService;
