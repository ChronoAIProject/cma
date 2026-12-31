//! Pure decisions used by the sandbox supervisor.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
#[path = "agent_attachment/rules.rs"]
pub mod attachment_rules;
#[path = "link/conversation_admission.rs"]
pub mod conversation_admission;
pub mod decisions;
#[path = "desktop_ownership/admission.rs"]
pub mod desktop_admission;
pub mod enforcement;
pub mod filesystem_rules;
pub mod home_binding;
pub mod observed_owner;
pub mod checkpoint_layout;
pub mod checkpoint_selection;
pub mod ledger_admission;
pub mod mutation_subject;
pub mod workspace_name;
pub mod serving_recovery;
pub mod upstream_policy;
pub mod retained_exclusions;
pub mod journal_operation;
pub mod journal_receipt;
pub mod skill_install_policy;
pub mod proxy_path;
pub mod upstream_route;
pub mod workspace_receipt_path;
#[path = "desktop_process/identity.rs"]
pub mod desktop_process_identity;
#[path = "desktop_ownership/custody.rs"]
pub mod desktop_custody;
#[path = "desktop_ownership/admission_plan.rs"]
pub mod desktop_admission_plan;
#[path = "writer_control_relay_maps/rules.rs"]
pub mod writer_map_rules;
