//! Agent Manager authentication and permission mapping.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
extern crate self as cma_auth;

#[cfg(test)]
#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection_fixture;

#[cfg(test)]
#[path = "../../cma/src/sandbox/credential/key_scope.rs"]
mod sandbox;

#[cfg(test)]
mod key_authority_tests;

#[cfg(test)]
#[path = "../../cma/src/composition/personal_services/reader.rs"]
mod personal_services_fixture;

#[doc(hidden)]
pub mod access_consent;
#[doc(hidden)]
pub mod access_browser;
#[doc(hidden)]
pub mod access_gap;
#[doc(hidden)]
pub mod access_offer;
#[doc(hidden)]
pub mod access_publication;
#[doc(hidden)]
pub mod access_renewal;
#[doc(hidden)]
pub mod renewal_checks;
#[doc(hidden)]
pub mod access_request;
#[doc(hidden)]
pub mod access_retirement;
#[doc(hidden)]
pub mod account_access_rules;
pub mod actor_links;
#[doc(hidden)]
pub mod actor_rules;
mod api_bearer;
pub mod auth;
#[doc(hidden)]
pub mod consent_guidance;
#[doc(hidden)]
pub mod consent_targets;
#[doc(hidden)]
pub mod credential_claims;
#[doc(hidden)]
pub mod credit_hint_rules;
#[doc(hidden)]
pub mod custody_rules;
pub mod diagnostic_format;
pub mod diagnostic_request;
pub mod diagnostics;
#[doc(hidden)]
pub mod fencing;
pub mod permissions;
pub mod profile;
pub mod provider;
mod proxy_grant;
mod records;
#[doc(hidden)]
pub mod person_access;
pub mod redirect_rules;
pub mod request_audit;
pub mod request_observation;
#[doc(hidden)]
pub mod retirement_custody;
#[doc(hidden)]
pub mod rules;
#[doc(hidden)]
pub mod owner_grant_fence;
pub mod service_config;
pub mod shutdown;
#[doc(hidden)]
pub mod standing_rules;
mod store;
pub mod token;

pub use api_bearer::ApiBearerCustody;
pub use records::{
    next_auth_counter, AccessHandle, BrowserLogin, DurableSubjectTokens, SecretDigest, SecretValue,
    SubjectAuthState, SubjectRefreshLease,
};

pub use proxy_grant::ProxyGrant;
pub use store::{AuthStore, LoginAttempt, RecoveryIntent, SignInSubject};

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod dependency_test_support;
