use cma_runtime::ledger_import_json::{
    JsonAdmission, json_admission, json_node_charge, json_node_quota,
};
use vstd::prelude::*;

verus! {

pub fn check_quota() {
    let quota = json_node_quota();
    assert(quota == Some(4096usize)); // checks json_node_quota_rule with ledger_import_json_client::check_quota in ledger_import_json::new_document_receives_4096_nodes
}

pub fn check_charge(remaining: Option<usize>) {
    let last = json_node_charge(Some(1));
    let refused = json_node_charge(Some(0));
    assert(last == Some(0usize) && refused.is_none()); // checks json_node_charge_rule with ledger_import_json_client::check_charge in ledger_import_json::last_node_is_charged_and_exhaustion_is_sticky

    let charged = json_node_charge(remaining);
    assert(charged.is_some() ==> charged.unwrap() as int + 1 == remaining.unwrap());
    assert(charged.is_none() ==> remaining.is_none() || remaining == Some(0usize));
}

pub fn check_admission() {
    let exhausted = json_admission(None, Err::<(), ()>(()));
    let invalid = json_admission(Some(0), Err::<(), ()>(()));
    let exact = json_admission(Some(0), Ok::<(), ()>(()));
    assert(exhausted == JsonAdmission::Capacity(4097) && invalid is Invalid && exact is CheckEnd); // checks json_admission_rule with ledger_import_json_client::check_admission in ledger_import_json::node_exhaustion_precedes_decoder_refusal
}

}
