use cma_conversation_service::observation_renewal_rules::{ObservationRenewal, observation_renewal};
use std::cmp::Ordering::{Equal, Greater, Less};

#[test]
fn renewal_samples_only_live_leases_and_requires_two_strict_deadlines() {
    use ObservationRenewal::*;
    assert_eq!(observation_renewal(None, None), Revoke);
    assert_eq!(observation_renewal(Some(Equal), Some(Less)), Revoke);
    assert_eq!(observation_renewal(Some(Less), None), ObserveProposed);
    assert_eq!(observation_renewal(Some(Less), Some(Equal)), Revoke);
    assert_eq!(observation_renewal(Some(Less), Some(Greater)), Revoke);
    assert_eq!(observation_renewal(Some(Less), Some(Less)), Renew);
}
