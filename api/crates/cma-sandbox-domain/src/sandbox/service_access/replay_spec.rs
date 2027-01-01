use crate::credential::service_access_successor::{service_grant_equality_rule, service_scope_preservation_rule};

verus! {

pub open spec fn access_replay_rule(receipt: AccessReceipt<'_>, same_record: bool, accepted: bool) -> bool {
    let same_receipt = match receipt {
        AccessReceipt::Revised { actual, stored } => service_scope_preservation_rule(Some(actual), Some(stored), true),
        AccessReceipt::Granted { actual, stored } =>
            actual is Some && service_grant_equality_rule(actual->0, stored, true),
    };
    accepted == (same_receipt && same_record)
}

} // verus!
