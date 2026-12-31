mod admission_fence_tests;
mod approval_delivery_cases;
mod command_authorization_tests;
mod command_driver_selection_tests;
mod command_driver_tests;
mod command_evidence_tests;
mod command_tests;
mod command_work_tests;
mod first_message_tests;
mod input_boundary_cases;
mod ledger_tests;
mod linear_input_tests;
mod live_skill_tests;
mod managed_context_tests;
mod message_admission_cases;
mod model_credit_admission_tests;
mod observation_tests;
mod preferences_tests;
mod queued_message_tests;
mod retired_prompt_tests;
mod settings_tests;
mod skill_contention_tests;
mod skill_upgrade_tests;
mod turn_control_cases;
mod turn_timeout_tests;

use std::sync::{atomic::Ordering, Arc};

use layer2_core::sandbox::agent_operation_test_support as fixtures;
use layer2_core::sandbox::store::{AgentConversationStore, AgentLogStore, AgentStore};
use layer2_core::sandbox::*;
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{ConversationInput, PermissionDecision};

use crate::agent_operation_service::MAX_OPERATION_COMMIT_RETRIES;
use crate::{AgentMessageOutcome, AgentOperationService};

use fixtures::*;
