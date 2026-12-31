//! Agent Manager authentication and permission mapping.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
extern crate self as cma_auth;

#[cfg(test)]
#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection_fixture;

#[doc(hidden)]
pub mod account_access_rules;
pub mod actor_links;
#[doc(hidden)]
pub mod actor_rules;
#[doc(hidden)]
pub mod actor_wakeup_rules;
mod api_bearer;
pub mod auth;
pub mod bot_key_rules;
#[doc(hidden)]
pub mod command_credential_rules;
#[doc(hidden)]
pub mod credential_claims;
#[doc(hidden)]
pub mod custody_rules;
pub mod diagnostic_format;
pub mod diagnostic_request;
pub mod diagnostics;
#[doc(hidden)]
pub mod fencing;
#[doc(hidden)]
pub mod login_callback_rules;
pub mod permissions;
pub mod profile;
pub mod provider;
mod proxy_grant;
mod records;
#[doc(hidden)]
pub mod redirect_rules;
pub mod request_audit;
pub mod request_observation;
#[doc(hidden)]
pub mod rules;
pub mod service_config;
#[doc(hidden)]
pub mod service_consent_rules;
#[doc(hidden)]
pub mod service_evidence_rules;
pub mod shutdown;
#[doc(hidden)]
pub mod standing_rules;
mod store;
pub mod token;

pub use api_bearer::ApiBearerCustody;
pub use records::{
    next_auth_counter, BrowserLogin, DurableSubjectTokens, SecretDigest, SecretValue,
    SubjectAuthState, SubjectRefreshLease,
};

pub use proxy_grant::ProxyGrant;
pub use store::{AuthStore, LoginAttempt, RecoveryIntent, SignInSubject};

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod dependency_test_support;
