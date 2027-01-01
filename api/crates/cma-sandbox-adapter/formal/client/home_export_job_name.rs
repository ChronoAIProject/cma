use cma_sandbox_adapter::home_export_job_name::home_export_job_prefix;
use vstd::prelude::*;

verus! {

pub fn check_home_export_job_prefix(digest: &[u8]) {
    let prefix = home_export_job_prefix(digest);
    assert((prefix is Some) == (digest@.len() > 47) // checks home_export_job_prefix_rule with check_home_export_job_prefix in home_export_job_spec::home_export_pod_keeps_the_exact_name_and_projected_annotations
        && (prefix is Some ==> prefix->Some_0@.len() == 48
            && forall |i: int| 0 <= i < 48 ==> (#[trigger] prefix->Some_0@[i]) == digest@[i]));
    let short = home_export_job_prefix(&[0u8; 47]);
    let exact = home_export_job_prefix(&[1u8; 48]);
    let long = home_export_job_prefix(&[2u8; 49]);
    assert(short is None && exact is Some && long is Some
        && exact->Some_0@.len() == 48 && long->Some_0@.len() == 48);
}

}
