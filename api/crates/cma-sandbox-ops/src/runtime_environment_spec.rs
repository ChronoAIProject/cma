use crate::runtime_key_order::ordered_latest_values_rule;

verus! {

pub open spec fn environment_fields_rule<'a, R>(
    sandbox: &'a str, cpu_millis: u32, memory_mib: u32, image: Option<&'a str>,
    entries: Vec<(&'a str, (usize, &'a str))>, reaches: R, access: ModelAccess, deployment: &'a str,
    output: EnvironmentFields<'a, R>,
) -> bool {
    &&& output.sandbox == sandbox
    &&& output.cpu_millis == cpu_millis
    &&& output.memory_mib == memory_mib
    &&& output.image == image
    &&& ordered_latest_values_rule(entries@, output.entries@)
    &&& output.reaches == reaches
    &&& (output.own_credential <==> access is OwnCredentials)
    &&& output.created_by == Some(deployment)
}

}
