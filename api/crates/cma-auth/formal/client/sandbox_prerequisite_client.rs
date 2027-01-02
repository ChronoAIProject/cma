use cma_auth::rules::sandbox_prerequisite_rules::{
    sandbox_access_has_text, sandbox_auth_checkpoint,
    SandboxAuthCheckpoint::{AccessLifetime, AccessToken, AfterRefresh, BeforeRefresh, Mode, Subject},
    SandboxAuthRefusal::{SetupRequired, Unavailable},
};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_auth_checkpoints(
    owner: &str, row_owner: &str, renewable: bool, access: Option<&str>,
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
    let checked_access = sandbox_auth_checkpoint(AccessToken(access));
    assert(checked_access == if sandbox_access_has_text(access) { Ok(()) } else { Err(Unavailable) });
    let absent_access = sandbox_auth_checkpoint(AccessToken(None));
    assert(absent_access == Err(Unavailable));

    let absent = sandbox_auth_checkpoint(AccessLifetime(None));
    let equal = sandbox_auth_checkpoint(AccessLifetime(Some(0)));
    let future = sandbox_auth_checkpoint(AccessLifetime(Some(1)));
    assert(absent == Err(Unavailable) && equal == Err(Unavailable) && future is Ok);
}

}
