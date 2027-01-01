use cma_core_store::sandbox_control_storage::authority::rules::*;
use vstd::prelude::*;

verus! {

fn only_current_rows_prove_the_authorized_request() {
    let unread = control_authority(true, None);
    let proved = control_authority(true, Some(true));
    let withdrawn = control_authority(true, Some(false));
    let changed = control_authority(false, Some(true));
    assert(unread is Unread && proved is Proved && withdrawn is Refused && changed is Refused); // checks control_proof_rule with control_authority_client::only_current_rows_prove_the_authorized_request in sandbox_control_authority::a_control_is_proved_only_by_its_current_rows
}

}
