//! Message and request rules used by the Codex ACP bridge.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod auth_delivery;
mod auth_rules;
mod bridge_open_rules;
mod lifecycle_rules;
mod mcp_rules;
mod message_kind;
mod mode_preset;
mod open_admission;
mod open_completion_challenge;
mod permission_selection;
mod prompt_routing;
mod rpc_id;
mod session_notification;
mod session_open_plan;
mod session_rules;
mod stop_plan;
mod wire_ids;

pub use auth_delivery::{
    account_publication, account_read_plan, cached_account_update, credential_reply,
    credential_request, keep_passed_token_field, login_delivery, login_destination,
    login_elicitation, login_kind, login_provider_call, login_readback, login_token_type,
    refresh_provider_tokens, retained_account, AccountPublication, AccountReadMode,
    AccountReadPlan, AuthValue, CachedAccount, CredentialReply, CredentialRequest,
    LoginDelivery, LoginDestination, LoginElicitation, LoginKind, LoginProviderCall,
    LoginReadback, LoginTokenType, ProviderTokens,
};
pub use auth_rules::{
    account_status, credential_mode, has_method_segment, login_declined, login_method,
    login_outcome, matches_method_segment, select_login_field, should_fetch_account, AccountStatus,
    CredentialMode, LoginMethod,
};
pub use bridge_open_rules::{
    can_install_open_session, carry_open_record, configured_provider, counted_native_open,
    evict_open_record, generation_target, has_session_title, keep_open_record,
    loaded_inventory_empty, native_open_effects, native_work_blocks_open, needs_loaded_inventory,
    open_query, plan_close_open, plan_session_load, publish_open_workspace, read_open_record,
    record_native_result, release_open_slot, reserve_open_slot, select_opened_thread,
    CloseOpenPlan, CompletedOpen, NativeOpenEffects, NativeOpenResult, OpenQuery,
    OpenSessionObservation, SessionLoadPlan,
};
pub use lifecycle_rules::{
    close_unsubscribe, completed_startup, persist_flush_budget, persist_request, persist_wait,
    process_factory, process_publication, process_read, process_start, queue_start,
    session_close_steps, session_list_cursor, session_list_entry, session_list_query, session_list_rows,
    ListCursor, PersistWait, ProcessFactory, ProcessRead, ProcessStart, SessionCloseStep,
    UNINITIALIZED_PROCESS,
};
pub use mcp_rules::{
    include_mcp_config, plan_mcp_server, require_http_header, stdio_env_pair, HeaderRefusal,
    McpServerFields, McpServerPlan,
};
pub use message_kind::{classify_message, MessageKind};
pub use mode_preset::{mode_from_native_policy, ModePreset};
pub use open_admission::{
    match_sent_server, matching_open_config, open_advance_evidence, open_binding_encoded_size,
    open_binding_inventory, open_bound_probe, open_inventory_evidence, open_queue_binding,
    open_read_binding, open_read_challenge, open_read_fields, open_read_session,
    open_server_observation, open_ticket_reservation, queued_ticket_index, BindingInventory,
    BoundOpenProbe, OpenInventoryEvidence, QueuedTarget, ReadOpenRefusal, TicketReservation,
};
pub use open_completion_challenge::{
    is_valid_open_completion_challenge, is_valid_server_name, valid_binding_servers,
};
pub use permission_selection::{translate_observed_permission, translate_permission_selection};
pub use prompt_routing::{
    buffered_frame_fits, matches_bound_turn, prompt_frame_size, push_prompt_frame,
    route_observed_prompt, route_prompt_frame, BufferedPrompt, PromptBufferBytes, PromptRoute,
    SESSION_METHODS,
};
pub use rpc_id::RpcId;
pub use session_notification::{
    live_provider_request, notification_consumed, notification_effect, session_close_identity,
    session_config_fields, session_failure_capability, session_generation_after_close,
    session_list_title, session_lookup, session_model_source, session_refresh, session_start,
    session_target_fields, validated_session_effort, wait_for_persist_flush, NotificationEffect,
    NotificationFields, SessionLookup, SessionModelSource, SessionParameterRefusal, SessionRefresh,
    SessionStart,
};
pub use session_open_plan::{
    needs_history_read, plan_native_open, queued_session_valid, record_workspace_matches,
    NativeOpenPlan, OpenKind, PendingOpen, SessionVersion,
};
pub use session_rules::{
    allows_reasoning_effort, first_exact_name, init_can_read, init_finished, init_process,
    init_should_queue, initialize_admitted, provider_request, purge_completed_persist,
    release_close_fence, same_session_instance, session_access, session_closing, session_config,
    session_probe, InitPhase, ProviderRequest, ReleasedCloseFence, SessionAccess, SessionConfig,
    SessionProbeFields,
};
pub use stop_plan::{matching_fence, plan_stop, FenceTarget, StopPlan};
pub use wire_ids::{is_valid_digest, is_valid_dispatch_key, is_valid_receipt};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
