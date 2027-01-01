use cma_sandbox_ops::lifecycle_connection_refusal_rules::LifecycleConnectionFailure::*;
use cma_sandbox_ops::lifecycle_connection_refusal_rules::{
    lifecycle_connection_refusal, LifecycleConnectionRefusal,
};
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_connection_refusal_rule(services: Vec<ServiceId>, detail: String) {
    let ghost actual = services@;
    let selected = lifecycle_connection_refusal(ConnectionsRequired(services));
    let setup = lifecycle_connection_refusal(SetupRequired);
    let unavailable = lifecycle_connection_refusal(Unavailable(detail));
    let ghost exact = (match &selected {
        LifecycleConnectionRefusal::Services(selected) => selected@ == actual,
        _ => false,
    }) && (match setup {
        LifecycleConnectionRefusal::Setup(service) => service@ == "cma-credentials"@,
        _ => false,
    }) && unavailable is Unavailable;
    assert(exact); // checks lifecycle_connection_refusal_rule with lifecycle_connection_refusal_client::check_lifecycle_connection_refusal_rule in lifecycle_validation::credential_refusal_retains_exact_services_and_setup_spelling
}

}
