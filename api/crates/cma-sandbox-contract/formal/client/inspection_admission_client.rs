use cma_sandbox_contract::inspection_admission_rules::{
    InspectionMode, inspection_fallback, inspection_pending, inspection_ready,
};
use vstd::prelude::*;

verus! {

pub fn check_inspection_pending() {
    let mode = InspectionMode::Pending(17u32);
    let pending = inspection_pending(&mode);
    assert(pending == Some(&17u32)); // checks inspection_pending_rule with inspection_admission_client::check_inspection_pending in inspection_admission::inspection_rules_preserve_mode_and_watch
    let immediate = InspectionMode::<u32>::OwnerReopen;
    let absent = inspection_pending(&immediate);
    assert(absent.is_none());
}

pub fn check_inspection_fallback() {
    let owner = inspection_fallback(&InspectionMode::<u32>::OwnerReopen);
    let publisher = inspection_fallback(&InspectionMode::<u32>::PublisherReopen);
    let install = inspection_fallback(&InspectionMode::<u32>::InitialInstall);
    let start = inspection_fallback(&InspectionMode::<u32>::ClaimedAgentStart);
    let ready = inspection_fallback(&InspectionMode::<u32>::Ready);
    let pending = inspection_fallback(&InspectionMode::Pending(17u32));
    assert(owner && publisher && install && start && !ready && !pending); // checks inspection_fallback_rule with inspection_admission_client::check_inspection_fallback in inspection_admission::inspection_rules_preserve_mode_and_watch
}

pub fn check_inspection_ready() {
    let immediate = inspection_ready(None);
    let pending = inspection_ready(Some(false));
    let released = inspection_ready(Some(true));
    assert(immediate && !pending && released); // checks inspection_ready_rule with inspection_admission_client::check_inspection_ready in inspection_admission::inspection_rules_preserve_mode_and_watch
}

}
