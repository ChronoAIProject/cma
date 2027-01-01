use cma_auth::account_access_rules::service_connection::*;
use vstd::prelude::*;

verus! {

pub fn check_service_connection(for_key: bool) {
    let org = ConnectionCandidate { exact_id: false, active: true, source: ConnectionSource::Organization { allowed: true } };
    let personal = ConnectionCandidate { exact_id: false, active: true, source: ConnectionSource::Personal };
    let inactive = ConnectionCandidate { exact_id: false, active: false, source: ConnectionSource::Personal };
    let exact = ConnectionCandidate { exact_id: true, active: true, source: ConnectionSource::Organization { allowed: true } };
    let preferred = select_service_connection(&[org, personal], for_key);
    let bound = select_service_connection(&[personal, exact], for_key);
    let tied = select_service_connection(&[org, org], for_key);
    let refused = select_service_connection(&[inactive, org], for_key);
    assert(preferred == Some(1usize) && bound == Some(1usize) && tied == Some(0usize));
    assert(refused is None); // checks service_connection_rule with service_connection_client::check_service_connection in account_access::service_connection_identity_precedes_availability
}

}
