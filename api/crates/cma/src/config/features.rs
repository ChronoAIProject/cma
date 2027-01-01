#[cfg(test)]
pub(super) use cma_agent_manager::config::features::GRADUATED;
pub(crate) use cma_agent_manager::config::features::{FeatureFlags, ManagedMachineUpdates};
pub(super) use cma_agent_manager::config::{features::flag, home_backup};

#[cfg(test)]
mod notification_tests;
#[cfg(test)]
#[path = "admission_control_tests.rs"]
mod admission_control_tests;
#[cfg(test)]
mod agent_event_page_tests;
#[cfg(test)]
mod approval_tests;
#[cfg(test)]
mod bot_effect_tests;
#[cfg(test)]
mod bounded_inactivity_log_tests;
#[cfg(test)]
mod capacity_tests;
#[cfg(test)]
mod close_retry_tests;
#[cfg(test)]
mod discovery_tests;
#[cfg(test)]
mod document_maintenance_tests;
#[cfg(test)]
mod failure_containment_tests;
#[cfg(test)]
mod home_backup_expiry_tests;
#[cfg(test)]
mod home_backup_tests;
#[cfg(test)]
#[path = "ingress_coordinator_tests.rs"]
mod ingress_coordinator_tests;
#[cfg(test)]
mod live_buffer_tests;
#[cfg(test)]
mod native_close_lane_tests;
#[cfg(test)]
mod native_create_retry_tests;
#[cfg(test)]
mod observation_tests;
#[cfg(test)]
mod ownership_retry_hint_tests;
#[cfg(test)]
mod paged_event_tests;
#[cfg(test)]
mod parent_pacing_tests;
#[cfg(test)]
mod pending_homes_tests;
#[cfg(test)]
mod permission_bound_tests;
#[cfg(test)]
mod raw_output_tests;
#[cfg(test)]
mod read_frame_tests;
#[cfg(test)]
mod reconciliation_tests;
#[cfg(test)]
mod relay_tests;
#[cfg(test)]
mod resource_list_tests;
#[cfg(test)]
mod response_tests;
#[cfg(test)]
mod retained_json_tests;
#[cfg(test)]
mod retry_single_marker_tests;
#[cfg(test)]
mod rollout_tail_tests;
#[cfg(test)]
mod runtime_loss_tests;
#[cfg(test)]
mod sandbox_batch_tests;
#[cfg(test)]
#[path = "sandbox_enrichment_tests.rs"]
mod sandbox_enrichment_tests;
#[cfg(test)]
#[path = "sandbox_projection_tests.rs"]
mod sandbox_projection_tests;
#[cfg(test)]
#[path = "sandbox_detail_diagnostics_tests.rs"]
mod sandbox_read_tests;
#[cfg(test)]
#[path = "scan_cooperation_tests.rs"]
mod scan_cooperation_tests;
#[cfg(test)]
mod segmentation_tests;
#[cfg(test)]
mod stale_turn_tests;
#[cfg(test)]
mod strict_inactivity_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transcript_tests;
#[cfg(test)]
mod usage_cursor_tests;
#[cfg(test)]
#[path = "features/visitor_defaults_tests.rs"]
mod visitor_defaults_tests;
#[cfg(test)]
mod work_retry_tests;
