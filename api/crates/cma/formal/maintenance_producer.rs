//! Focused Verus entry point for pure rules called by the Agent Manager binary.
#![feature(proc_macro_hygiene)]

#[path = "../src/sandbox/credential/maintenance_rules.rs"]
pub mod maintenance_rules;
#[path = "../src/sandbox/agent_worker/startup_support/settings_rules.rs"]
pub mod settings_rules;
#[path = "../src/agent_manager/takeover/startup_rules.rs"]
pub mod startup_rules;
#[path = "../src/store/work_schema/credential_maintenance/renewal/wake_revision_rules.rs"]
pub mod wake_revision_rules;
#[path = "../src/sandbox/live_agents/recovery/wake_rule.rs"]
pub mod wake_rule;

#[path = "../src/sandbox/live_agents/input_rule.rs"]
pub mod input_rule;
