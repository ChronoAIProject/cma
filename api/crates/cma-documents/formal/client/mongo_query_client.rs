use cma_documents::rules::mongo_query::*;
use cma_documents::rules::{NamespaceBinding, SettlementBinding};
use vstd::prelude::*;

verus! {

pub fn check_expired_source(after: &str, now: i64, limit: i64) {
    let plan = expired_source(Some(after), now, limit);
    let start = expired_source(None, 17, 4);
    let ghost exact = plan.kind@ == "source_commit"@ && plan.authority_version == 1 && plan.state@ == "delete_pending"@
        && plan.after@ == after@ && plan.before@ == "source_commit;"@ && plan.ascending == 1
        && plan.through_millis == now && plan.limit == limit && plan.expiry_operator@ == "$lte"@
        && plan.after_operator@ == "$gt"@ && plan.before_operator@ == "$lt"@;
    assert(exact && start.after@ == "source_commit:"@ && start.through_millis == 17 && start.limit == 4); // checks expired_source_result with mongo_query_client::check_expired_source in mongo_authority_scan_boundaries
}

pub fn check_accounting_scan(after: &str) {
    let plan = accounting_scan(Some(after));
    let start = accounting_scan(None);
    assert(plan.kind@ == "object"@ && plan.after@ == after@ && start.after@ == "object:"@ && plan.before@ == "object;"@ && plan.ascending == 1 && plan.limit == 96 && plan.after_operator@ == "$gt"@ && plan.before_operator@ == "$lt"@); // checks accounting_scan_result with mongo_query_client::check_accounting_scan in mongo_authority_scan_boundaries
}

pub fn check_namespace_install(activation: &str, inventory: &str, namespace: &str) {
    let plan = namespace_install(NamespaceBinding { activation, inventory, namespace });
    assert(plan.id@ == "activation"@ && plan.phase@ == "ready"@ && plan.activation@ == activation@ && plan.inventory@ == inventory@ && plan.namespace@ == namespace@ && !plan.namespace_exists && plan.enable_generations); // checks namespace_install_result with mongo_query_client::check_namespace_install in mongo_authority_scan_boundaries
}

pub fn check_ready_binding(binding: SettlementBinding) {
    let scanned = ready_binding(binding, BindingWrite::Scan);
    let enabled = ready_binding(binding, BindingWrite::Enable);
    let ghost identity = scanned.id@ == "activation"@ && scanned.phase@ == "ready"@ && scanned.activation@ == binding.activation@
        && scanned.inventory@ == binding.inventory@ && scanned.namespace@ == binding.namespace@
        && scanned.bound_at_millis == binding.bound_at_millis;
    assert(identity && scanned.expected_generations == Some(true) && enabled.expected_generations is None); // checks ready_binding_result with mongo_query_client::check_ready_binding in mongo_authority_scan_boundaries
}

pub fn check_serial_guard(expected: i64) {
    let next = serial_guard(Some(expected));
    let start = serial_guard(None);
    assert(next == SerialGuard::Exact(expected) && start == SerialGuard::MissingOrInitial(0)); // checks serial_guard_result with mongo_query_client::check_serial_guard in mongo_authority_scan_boundaries
}

}
