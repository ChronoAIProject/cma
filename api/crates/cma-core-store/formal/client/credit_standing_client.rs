use cma_core_store::credit_standing::rules::{admission_read, AdmissionRead};
use vstd::prelude::*;

verus! {
    pub fn only_an_installed_service_needs_preflight(service: u64, check: u8) {
        let no_service = admission_read(None::<u64>, Some(check));
        let neither = admission_read(None::<u64>, None::<u8>);
        let missing = admission_read(Some(service), None::<u8>);
        let read = admission_read(Some(service), Some(check));
        assert(no_service is Allowed && neither is Allowed && missing is Unavailable && read == AdmissionRead::Check(service, check)); // checks admission_read_rule with credit_standing_client::only_an_installed_service_needs_preflight in credit_standing::only_an_installed_service_needs_preflight
    }
}
