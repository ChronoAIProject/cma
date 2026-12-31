use cma_conversation_service::relay_diagnostic_policy::relay_recovery_outcome;
use vstd::prelude::*;

verus! {

pub fn check_relay_recovery_outcome(received: u16) {
    proof {
        reveal_strlit("started");
        reveal_strlit("recovered");
        reveal_strlit("refused");
    }
    let start = relay_recovery_outcome(None);
    let boundary = relay_recovery_outcome(Some(299));
    let refusal = relay_recovery_outcome(Some(300));
    assert(start@ == "started"@ && boundary@ == "recovered"@ && refusal@ == "refused"@); // checks relay_recovery_outcome_rule with check_relay_recovery_outcome in relay_diagnostic_policy::reports_absent_status_and_the_complete_success_range
    let observed = relay_recovery_outcome(Some(received));
    assert(observed@ == "recovered"@ <==> 200 <= received < 300);
}

}
