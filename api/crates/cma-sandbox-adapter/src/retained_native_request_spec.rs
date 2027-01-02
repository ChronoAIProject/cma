use cma_runtime_wire::home_volume::volume_scope_text;

verus! {

pub open spec fn native_field_presence_rule(
    prior: Seq<ClaimField>, present: bool, next: Seq<ClaimField>,
) -> bool {
    next =~= prior.push(if present { Present } else { Absent })
}

pub open spec fn native_field_count_rule(
    prior: Seq<ClaimField>, count: usize, next: Seq<ClaimField>,
) -> bool {
    next =~= prior.push(Count(count))
}

pub open spec fn native_label_pair_rule(
    prior: Seq<ClaimField>, key: &str, value: &str, next: Seq<ClaimField>,
) -> bool {
    next =~= prior + seq![Text(key), Text(value)]
}

pub open spec fn native_port_fields_rule<'a>(
    prior: Seq<ClaimField<'a>>, end: Option<i32>, start: Option<RetainedPort<'a>>,
    protocol: Option<&'a str>, next: Seq<ClaimField<'a>>,
) -> bool {
    let last_port = match end {
        Some(end) => seq![Present, Signed(end)],
        None => seq![Absent],
    };
    let first_port = match start {
        Some(RetainedPort::Number(start)) => seq![Present, Signed(start)],
        Some(RetainedPort::Name(start)) => seq![Present, Text(start)],
        None => seq![Absent],
    };
    let transfer = match protocol {
        Some(protocol) => seq![Present, Text(protocol)],
        None => seq![Absent],
    };
    next =~= prior + last_port + first_port + transfer
}

pub open spec fn native_request_fields_rule(
    prior: Seq<ClaimField<'_>>, header: NativeRequestHeader<'_>, next: Seq<ClaimField<'_>>,
) -> bool {
    let binding = seq![
        Number(header.runtime_generation), Text(header.name), Text(header.uid),
        Text(header.template_name), Text(header.template_uid), Text(header.config_sha256),
    ];
    let image = seq![
        Flag(header.cold_canary), Number(header.generation), Text(header.uri),
        Number(header.cpu_millis as u64), Number(header.memory_mib as u64),
    ];
    next =~= prior + binding + image
}

pub open spec fn policy_text(field: ClaimField<'_>, expected: Seq<char>) -> bool {
    match field {
        Text(value) => value@ == expected,
        _ => false,
    }
}

pub open spec fn native_policy_projection_rule(
    prior: Seq<ClaimField<'_>>, policy: &HomeVolumePolicy, next: Seq<ClaimField<'_>>,
) -> bool {
    let mode = if policy.mode is LegacySnapshot { 0u64 }
        else if policy.mode is NativeVctEmptyV1 { 1u64 } else { 2u64 };
    let start = prior.len() as int;
    &&& next.len() == prior.len() + 5
    &&& next.take(start) =~= prior
    &&& next[start] == Number(mode)
    &&& policy_text(next[start + 1], policy.storage_class@)
    &&& next[start + 2] == Number(policy.capacity_gib as u64)
    &&& policy_text(next[start + 3], policy.template_name@)
    &&& policy_text(next[start + 4], policy.template_generation@)
}

pub open spec fn native_pod_prefix<'a>(
    prior: Seq<ClaimField<'a>>, account: &'a str, class: Option<&'a str>, count: usize,
) -> Seq<ClaimField<'a>> {
    let runtime = match class {
        None => seq![Absent],
        Some(value) => seq![Present, Text(value)],
    };
    prior + seq![Text(account)] + runtime + seq![Count(count)]
}

pub open spec fn native_pod_prefix_rule(
    prior: Seq<ClaimField<'_>>, account: &str, class: Option<&str>,
    secrets: Seq<String>, next: Seq<ClaimField<'_>>,
) -> bool {
    let prefix = native_pod_prefix(prior, account, class, secrets.len() as usize);
    &&& next.len() == prefix.len() + secrets.len()
    &&& next.take(prefix.len() as int) =~= prefix
    &&& forall|i: int| 0 <= i < secrets.len() ==>
        policy_text(#[trigger] next[prefix.len() + i], secrets[i]@)
}

pub open spec fn native_fs_group_rule(
    prior: Seq<ClaimField<'_>>, group: Option<()>, next: Seq<ClaimField<'_>>,
) -> bool {
    let setting = if group is None { seq![Absent] } else { seq![Present, Number(0)] };
    next =~= prior + setting
}

pub open spec fn native_home_projection_rule(
    prior: Seq<ClaimField<'_>>, request: &HomeVolumeRequest, next: Seq<ClaimField<'_>>,
) -> bool {
    let start = prior.len() as int;
    let stop = start + 7;
    let source = match &request.scope {
        None => next.len() == stop + 1 && next[stop] is Absent,
        Some(scope) => next.len() == stop + 2 && next[stop] is Present
            && policy_text(next[stop + 1], volume_scope_text(scope)),
    };
    &&& next.take(start) =~= prior
    &&& policy_text(next[start], request.volume_id@)
    &&& policy_text(next[start + 1], request.sandbox_id@)
    &&& native_policy_projection_rule(next.take(start + 2), &request.policy, next.take(stop))
    &&& source
}

pub open spec fn network_fields_view<'a>(network: &Option<Vec<ClaimField<'a>>>) -> Option<Seq<ClaimField<'a>>> {
    match network {
        None => None,
        Some(fields) => Some(fields@),
    }
}

pub open spec fn native_request_segments<'a>(
    parts: &NativeRequestParts<'a>,
    labels: Seq<ClaimField<'a>>,
    network: Option<Seq<ClaimField<'a>>>,
    header: Seq<ClaimField<'a>>,
    image: Seq<ClaimField<'a>>,
    template: Seq<ClaimField<'a>>,
    pod: Seq<ClaimField<'a>>,
    with_network: Seq<ClaimField<'a>>,
    with_group: Seq<ClaimField<'a>>,
    result: Seq<ClaimField<'a>>,
) -> bool {
    &&& native_request_fields_rule(Seq::empty(), parts.header, header)
    &&& image =~= header + labels
    &&& native_policy_projection_rule(image, parts.template_home, template)
    &&& native_pod_prefix_rule(template, parts.service_account, parts.runtime_class, parts.image_pull_secrets@, pod)
    &&& with_network =~= match network {
        None => pod.push(Absent),
        Some(network) => pod.push(Present) + network,
    }
    &&& native_fs_group_rule(with_network, parts.fs_group, with_group)
    &&& native_home_projection_rule(with_group, parts.home, result)
}

pub open spec fn native_request_encoding<'a>(
    parts: &NativeRequestParts<'a>,
    labels: Seq<ClaimField<'a>>,
    network: Option<Seq<ClaimField<'a>>>,
    result: Seq<ClaimField<'a>>,
) -> bool {
    exists |header, image, template, pod, with_network, with_group|
        #[trigger] native_request_segments(parts, labels, network, header, image, template, pod, with_network, with_group, result)
}

}
