//! Who is asked whether a person can still sign in.
use cma_am_auth::auth::AuthState;
use layer2_core::account_presence::{AccountPresence, UnaskedAccounts};
use std::sync::Arc;

/// The identity source this process signs people in with, asked directly.
/// Where there is none, nobody can be answered for and no run is taken:
/// there is no setting that takes one unasked.
pub(super) fn presence(auth: &AuthState) -> Arc<dyn AccountPresence> {
    match auth.account_presence() {
        Some(source) => Arc::new(source),
        None => Arc::new(UnaskedAccounts),
    }
}
