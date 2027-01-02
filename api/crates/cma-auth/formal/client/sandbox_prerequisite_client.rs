use cma_auth::rules::sandbox_prerequisite_rules::{
    legacy_renewal_available, sandbox_auth_checkpoint,
    SandboxAuthCheckpoint::{AccessLifetime, AccessToken, AfterRefresh, BeforeRefresh, Mode, Subject},
    SandboxAuthRefusal::{SetupRequired, Unavailable},
};
use vstd::prelude::*;

verus! {

pub fn check_legacy_renewal_availability() {
    let absent = legacy_renewal_available(None);
    let blank = legacy_renewal_available(Some(false));
    let text = legacy_renewal_available(Some(true));
    assert(!absent && !blank && text); // checks legacy_renewal_available_result with check_legacy_renewal_availability in sandbox_prerequisite::sandbox_auth_requires_present_legacy_renewal_text
}

pub fn check_sandbox_auth_checkpoints(
    owner: &str, row_owner: &str, renewable: bool,
) {
    let disabled = sandbox_auth_checkpoint(Mode { provider: false });
    assert(disabled == Err(Unavailable)); // checks sandbox_auth_checkpoint_result with check_sandbox_auth_checkpoints in sandbox_prerequisite::sandbox_auth_preserves_owner_and_refresh_precedence
    let enabled = sandbox_auth_checkpoint(Mode { provider: true });
    assert(enabled is Ok);
    let missing = sandbox_auth_checkpoint(Subject { expected: owner, stored: None });
    assert(missing == Err(SetupRequired));
    let found = sandbox_auth_checkpoint(Subject { expected: owner, stored: Some(row_owner) });
    assert(found == if owner@ == row_owner@ { Ok(()) } else { Err(Unavailable) });

    let before = sandbox_auth_checkpoint(BeforeRefresh { renewable });
    assert(before == if renewable { Ok(()) } else { Err(SetupRequired) });
    let after = sandbox_auth_checkpoint(AfterRefresh { renewable });
    assert(after == if renewable { Ok(()) } else { Err(SetupRequired) });
    let absent_access = sandbox_auth_checkpoint(AccessToken(None));
    let blank_access = sandbox_auth_checkpoint(AccessToken(Some(false)));
    let present_access = sandbox_auth_checkpoint(AccessToken(Some(true)));
    assert(absent_access == Err(Unavailable) && blank_access == Err(Unavailable));
    assert(present_access is Ok);

    let absent = sandbox_auth_checkpoint(AccessLifetime(None));
    let equal = sandbox_auth_checkpoint(AccessLifetime(Some(0)));
    let future = sandbox_auth_checkpoint(AccessLifetime(Some(1)));
    assert(absent == Err(Unavailable) && equal == Err(Unavailable) && future is Ok);
}

}
