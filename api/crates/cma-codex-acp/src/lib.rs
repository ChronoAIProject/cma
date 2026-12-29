//! Message and request rules used by the Codex ACP bridge.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod message_kind;
mod mode_preset;
mod open_completion_challenge;
mod permission_selection;
mod prompt_routing;
mod rpc_id;
mod session_open_plan;
mod stop_plan;
mod wire_ids;

pub use message_kind::{classify_message, MessageKind};
pub use mode_preset::{mode_from_native_policy, ModePreset};
pub use open_completion_challenge::{
    is_valid_open_completion_challenge, is_valid_server_name, valid_binding_servers,
};
pub use permission_selection::translate_permission_selection;
pub use prompt_routing::{
    buffered_frame_fits, matches_bound_turn, route_prompt_frame, PromptBufferBytes, PromptRoute,
};
pub use rpc_id::RpcId;
pub use session_open_plan::{
    needs_history_read, plan_native_open, plan_session_history, queued_session_valid,
    record_workspace_matches, NativeOpenPlan, OpenKind, PendingOpen, SessionHistory,
    SessionVersion,
};
pub use stop_plan::{matching_fence, plan_stop, FenceTarget, StopPlan};
pub use wire_ids::{is_valid_digest, is_valid_dispatch_key, is_valid_receipt};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
