//! Pure decisions used by the sandbox supervisor.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission;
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
pub mod mutation_receipt;
pub mod skill_custody;
pub mod skill_install_policy;
pub mod proxy_path;
pub mod upstream_route;
pub mod workspace_receipt_path;

pub mod held_import_rules;

pub mod install_state_rules;

pub mod fs_durability_rules;

pub mod slot_receipt_rules;

pub mod retained_trash_source;
pub mod workspace_journal_rules;

pub mod install_replay_plan;
pub mod slot_purge_plan;

pub mod workspace_removal_pending_rules;

pub mod workspace_trash_rules;

#[path = "desktop_process/identity.rs"]
pub mod desktop_process_identity;

#[path = "desktop_ownership/admission_plan.rs"]
pub mod desktop_admission_plan;

#[path = "desktop_ownership/custody.rs"]
pub mod desktop_custody;

#[path = "writer_control_relay_maps/rules.rs"]
pub mod writer_map_rules;

#[path = "link/conversation_admission.rs"]
pub mod conversation_admission;

#[path = "writer_control_relay_maps/selection.rs"]
pub mod writer_map_selection;
#[path = "writer_control_relay_maps/parser.rs"]
pub mod writer_map_parser;

#[path = "writer_control_relay_maps/inventory.rs"]
pub mod writer_map_inventory;

#[path = "manager_ownership/manager_plan.rs"]
pub mod manager_ownership_plan;

pub mod held_storage_rules;
pub mod retirement_stage_rules;

pub mod ledger_archive_rules;

pub mod ledger_retirement_preview_rules;

pub mod retirement_rules;
