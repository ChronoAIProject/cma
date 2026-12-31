//! Technical OAuth transport shared by independently configured services.
//! Each caller supplies its own client, cookie keys and exclusive DB collections.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod bearer;
mod bearer_headers;
mod bounded_text;
pub mod browser;
mod browser_policy;
mod evidence;
pub mod mongodb_authority;
mod nyx;
mod permissions;
pub mod request_audit;
mod service_key;
pub mod session;
pub mod signing_keys;
use bounded_text::bounded_text;
pub use nyx::{AuthError, NyxIdAuth, Principal};
pub use service_key::{is_service_key, ServiceKeyAuth, ServiceKeyPrincipal};
#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
#[cfg(verus_keep_ghost)]
include!("service_key_spec.rs");
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Service {
    EventGateway,
}
impl Service {
    /// Rule — The Gateway resource and cookie slug is cma-event-gateway.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_slug_rule(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn slug(self) -> &'static str {
        match self {
            Self::EventGateway => "cma-event-gateway",
        }
    }
    /// Rule — The Gateway permission namespace is cma-eg.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_permission_prefix_rule(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn permission_prefix(self) -> &'static str {
        match self {
            Self::EventGateway => "cma-eg",
        }
    }
}
pub mod retry_after;
