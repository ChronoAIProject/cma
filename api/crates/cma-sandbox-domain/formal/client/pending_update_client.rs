use cma_sandbox_domain::{lifecycle::PendingFollowupUpdate, SandboxModelError};
use vstd::prelude::*;

verus! {

pub fn check_pending_update_refusal(target: String) {
    let expected = target.as_str();
    let result = PendingFollowupUpdate::from_target(target.clone());
    proof { reveal_strlit("sandbox.pending_followup_update"); }
    if let Ok(ref pin) = result {
        let retained = pin.as_str();
        assert(retained@ == expected@); // checks pending_update_borrow with pending_update_client::check_pending_update_refusal in pending_update::pending_target_uses_the_exact_image_and_field_error
    }
    if let Err(error) = result {
        match error {
            SandboxModelError::InvalidValue { field } => {
                assert(field@ == "sandbox.pending_followup_update"@); // checks pending_update_result with pending_update_client::check_pending_update_refusal in pending_update::pending_target_uses_the_exact_image_and_field_error
            },
            _ => { assert(false); },
        }
    }
    let rejected = PendingFollowupUpdate::from_target("tag".to_owned());
    proof {
        reveal_strlit("tag");
        vstd::string::is_ascii_spec_bytes("tag");
    }
    assert(rejected is Err);
}

}
