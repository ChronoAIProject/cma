mod admission_fence_tests;
mod approval_delivery_cases;
mod first_message_tests;
mod input_boundary_cases;
mod live_skill_tests;
mod message_admission_cases;
mod skill_contention_tests;
mod skill_upgrade_tests;
mod turn_control_cases;
mod preferences_tests;
mod settings_tests;

use std::sync::{atomic::Ordering, Arc};

use layer2_core::sandbox::agent_operation_test_support as fixtures;
use layer2_core::sandbox::store::{AgentConversationStore, AgentLogStore, AgentStore};
use layer2_core::sandbox::*;
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{ConversationInput, PermissionDecision};

use crate::agent_operation_service::MAX_OPERATION_COMMIT_RETRIES;
use crate::{AgentMessageOutcome, AgentOperationReceipt, AgentOperationService};

use fixtures::*;
