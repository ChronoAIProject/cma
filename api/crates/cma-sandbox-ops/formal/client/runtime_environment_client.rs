use cma_sandbox_ops::runtime_environment::environment_fields;
use cma_sandbox_ops::runtime_key_order::{latest_prefix, ordered_latest_values};
use cma_sandbox_ops::runtime_mapping_rules::ModelAccess;
use cma_types::content_digest::order::ordered_permutation;
use vstd::prelude::*;

verus! {

pub fn check_ordered_latest_values<'a, T: Copy>(entries: Vec<(&'a str, (usize, T))>) {
    let ghost original = entries@;
    let values = ordered_latest_values(entries);
    let ghost exact = exists|sorted: Seq<(&str, (usize, T))>|
        ordered_permutation(original, sorted) && latest_prefix(sorted, values@, sorted.len());
    assert(exact); // checks ordered_latest_values_rule with runtime_environment_client::check_ordered_latest_values in runtime_mapping::environment_uses_the_profile_credential_mode
}

pub fn check_environment_fields<'a, R>(
    sandbox: &'a str, cpu: u32, memory: u32, image: Option<&'a str>,
    entries: Vec<(&'a str, (usize, &'a str))>, reaches: R, access: ModelAccess, deployment: &'a str,
) {
    let ghost original = entries@;
    let ghost services = reaches;
    let fields = environment_fields(sandbox, cpu, memory, image, entries, reaches, access, deployment);
    let ghost exact = fields.sandbox == sandbox && fields.cpu_millis == cpu && fields.memory_mib == memory
        && fields.image == image && fields.reaches == services && fields.created_by == Some(deployment)
        && (fields.own_credential <==> access is OwnCredentials)
        && (exists|sorted: Seq<(&str, (usize, &str))>|
            ordered_permutation(original, sorted) && latest_prefix(sorted, fields.entries@, sorted.len()));
    assert(exact); // checks environment_fields_rule with runtime_environment_client::check_environment_fields in runtime_mapping::environment_uses_the_profile_credential_mode
}

}
