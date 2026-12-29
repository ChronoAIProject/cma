//! Message and request rules used by the Codex ACP bridge.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod message_kind;
mod open_completion_challenge;
mod permission_selection;
mod prompt_routing;
mod rpc_id;

pub use message_kind::{classify_message, MessageKind};
pub use open_completion_challenge::is_valid_open_completion_challenge;
pub use permission_selection::translate_permission_selection;
pub use prompt_routing::{buffered_frame_fits, route_prompt_frame, PromptRoute};
pub use rpc_id::RpcId;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
