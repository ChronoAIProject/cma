//! Admission of the recorded native Claim authority fields.

use cma_runtime_wire::agent_sandbox::model::dns_label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("claim_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PoolClaimAuthority<'a> {
    pub runtime_generation: u64,
    pub home_matches: bool,
    pub digest_valid: bool,
    pub service_account: &'a str,
    pub runtime_class: Option<&'a str>,
    pub pull_secrets: &'a [&'a str],
    pub pool_name: &'a str,
    pub pool_uid: &'a str,
    pub template_name: &'a str,
    pub template_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_pull_secrets_rule(labels@, result)))]
pub fn pool_claim_pull_secrets_valid(labels: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= labels@.len(),
            pool_claim_valid_label_prefix(labels@, index as int),
        decreases labels@.len() - index,
    ))]
    while index < labels.len() {
        if !dns_label(labels[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let rejected = index as int;
                assert(!dns_label_rule(labels@[rejected].spec_bytes()));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_authority_rule(fields, result)))]
pub fn pool_claim_authority_allowed(fields: PoolClaimAuthority<'_>) -> bool {
    fields.runtime_generation != 0
        && fields.home_matches
        && fields.digest_valid
        && dns_label(fields.service_account)
        && match fields.runtime_class {
            Some(class) => dns_label(class),
            None => true,
        }
        && pool_claim_pull_secrets_valid(fields.pull_secrets)
        && dns_label(fields.pool_name)
        && dns_label(fields.pool_uid)
        && dns_label(fields.template_name)
        && dns_label(fields.template_uid)
}
