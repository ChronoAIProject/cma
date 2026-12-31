use cma_sandbox_adapter::attachment_upload_policy::{
    attachment_home_admission, attachment_process_admission, AttachmentHomeAdmission,
    AttachmentHomeMode,
};
use vstd::prelude::*;

verus! {

pub fn check_attachment_home(
    home: Option<(u64, AttachmentHomeMode)>,
    observed: (&str, u64),
    requested: (&str, u64),
) {
    let result = attachment_home_admission(home, observed, requested);
    assert({ // checks attachment_home_admission_rule with check_attachment_home in attachment_upload::attachment_upload_preserves_admission_and_effect_order
        &&& (result is Unsupported) == (home is None || !(home->Some_0.1 is Full))
        &&& (result is Accepted) == (home is Some && home->Some_0.1 is Full
            && observed.0@ == requested.0@ && observed.1 == requested.1)
        &&& match result {
            AttachmentHomeAdmission::Accepted(selected) => selected == home->Some_0.0,
            _ => true,
        }
    });
    let requested = ("sandbox", 3);
    let absent = attachment_home_admission::<u64>(None, ("sandbox", 4), requested);
    let stale = attachment_home_admission(
        Some((42u64, AttachmentHomeMode::Full)), ("sandbox", 4), requested,
    );
    let exact = attachment_home_admission(
        Some((42u64, AttachmentHomeMode::Full)), requested, requested,
    );
    assert(absent is Unsupported && stale is RuntimeChanged && exact is Accepted);
    assert(exact == AttachmentHomeAdmission::Accepted(42u64));
}

pub fn check_attachment_process(
    supported: bool,
    observed: &str,
    requested: &str,
    credential_ready: bool,
    restore_pending: bool,
) {
    let result = attachment_process_admission(
        supported, observed, requested, credential_ready, restore_pending,
    );
    assert({ // checks attachment_process_admission_rule with check_attachment_process in attachment_upload::attachment_upload_preserves_admission_and_effect_order
        &&& (result is Unsupported) == !supported
        &&& (result is ProcessChanged) == (supported
            && (observed@ != requested@ || !credential_ready || restore_pending))
        &&& (result is Accepted) == (supported && observed@ == requested@
            && credential_ready && !restore_pending)
    });
    let unavailable = attachment_process_admission(false, "boot", "boot", true, false);
    let ready = attachment_process_admission(true, "boot", "boot", true, false);
    let restoring = attachment_process_admission(true, "boot", "boot", true, true);
    assert(unavailable is Unsupported && ready is Accepted && restoring is ProcessChanged);
}

}
