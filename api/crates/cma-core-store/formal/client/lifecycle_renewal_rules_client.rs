use cma_core_store::operation_rules::lifecycle_renewal_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_renewal_readback(unclear: u8) {
    let empty: &[u16] = &[];
    let exact: &[u16] = &[17u16];
    let no_evidence = renewal_readback(RenewalCommit::Unknown, empty, unclear);
    let partial = renewal_readback(RenewalCommit::AcknowledgedPartial, empty, unclear);
    let exact_unknown = renewal_readback(RenewalCommit::Unknown, exact, unclear);
    let exact_partial = renewal_readback(RenewalCommit::AcknowledgedPartial, exact, unclear);
    assert(no_evidence == Err::<(), u8>(unclear) && partial is Ok && exact_unknown is Ok && exact_partial is Ok); // checks renewal_readback_rule with lifecycle_renewal_rules_client::check_renewal_readback in lifecycle_renewal_rules::renewal_readback_keeps_the_empty_list_only_after_acknowledgement
}

} // verus!
