use cma_runtime_wire::home_volume::{volume_scope_text, HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest};
use cma_sandbox_adapter::retained_native_request::{
    append_native_field_count, append_native_field_presence, append_native_fs_group,
    append_native_home_projection, append_native_label_pair, append_native_pod_prefix,
    append_native_policy_projection, append_native_port, append_native_request_fields,
    encode_native_request, native_request_segments, NativeRequestHeader, NativeRequestParts, RetainedPort,
};
use cma_sandbox_contract::native_authority::ClaimField::{self, Absent, Count, Flag, Number, Present, Signed, Text};
use vstd::prelude::*;

verus! {

pub fn check_native_field_presence(present: bool) {
    let mut fields = Vec::new();
    fields.push(Number(7));
    append_native_field_presence(&mut fields, present);
    assert(fields@.len() == 2 && fields@[0] == Number(7) && (present ==> fields@[1] is Present) && (!present ==> fields@[1] is Absent)); // checks native_field_presence_rule with retained_native_request_client::check_native_field_presence in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    let mut both = Vec::new();
    append_native_field_presence(&mut both, false);
    append_native_field_presence(&mut both, true);
    assert(both@ =~= seq![Absent, Present]);
}

pub fn check_native_field_count(count: usize) {
    let mut fields = Vec::new();
    fields.push(Present);
    append_native_field_count(&mut fields, count);
    assert(fields@ =~= seq![Present, Count(count)]); // checks native_field_count_rule with retained_native_request_client::check_native_field_count in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    let mut limits = Vec::new();
    append_native_field_count(&mut limits, 0);
    append_native_field_count(&mut limits, 64);
    assert(limits@ =~= seq![Count(0), Count(64)]);
}

pub fn check_native_label_pair(key: &str, value: &str) {
    let mut fields = Vec::new();
    fields.push(Count(1));
    append_native_label_pair(&mut fields, key, value);
    assert(fields@ =~= seq![Count(1), Text(key), Text(value)]); // checks native_label_pair_rule with retained_native_request_client::check_native_label_pair in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    let mut pair = Vec::new();
    append_native_label_pair(&mut pair, "a", "");
    assert(pair@ =~= seq![Text("a"), Text("")]);
}

pub fn check_native_port_fields(end: Option<i32>, start: Option<RetainedPort>, protocol: Option<&str>) {
    let ghost original = start;
    let mut fields = Vec::new();
    fields.push(Count(1));
    append_native_port(&mut fields, end, start, protocol);
    let ghost expected_end = match end {
        None => seq![Absent],
        Some(value) => seq![Present, Signed(value)],
    };
    let ghost expected_start = match original {
        None => seq![Absent],
        Some(RetainedPort::Number(number)) => seq![Present, Signed(number)],
        Some(RetainedPort::Name(name)) => seq![Present, Text(name)],
    };
    let ghost expected_protocol = match protocol {
        None => seq![Absent],
        Some(name) => seq![Present, Text(name)],
    };
    assert(fields@ =~= seq![Count(1)] + expected_end + expected_start + expected_protocol); // checks native_port_fields_rule with retained_native_request_client::check_native_port_fields in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    let mut number = Vec::new();
    append_native_port(&mut number, Some(81), Some(RetainedPort::Number(80)), Some("TCP"));
    assert(number@ =~= seq![Present, Signed(81), Present, Signed(80), Present, Text("TCP")]);
    let mut name = Vec::new();
    append_native_port(&mut name, None, Some(RetainedPort::Name("80")), None);
    assert(name@ =~= seq![Absent, Present, Text("80"), Absent]);
}

pub open spec fn retained_text(field: ClaimField, expected: Seq<char>) -> bool {
    match field {
        Text(value) => value@ == expected,
        _ => false,
    }
}

pub fn check_native_request_fields(header: NativeRequestHeader<'_>) {
    let ghost original = header;
    let mut fields = Vec::new();
    fields.push(Present);
    append_native_request_fields(&mut fields, header);
    assert(fields@.len() == 12 && fields@[0] is Present && fields@[1] == Number(original.runtime_generation) && fields@[8] == Number(original.generation)); // checks native_request_fields_rule with retained_native_request_client::check_native_request_fields in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    assert(fields@[2] == Text(original.name) && fields@[3] == Text(original.uid));
    assert(fields@[4] == Text(original.template_name) && fields@[5] == Text(original.template_uid));
    assert(fields@[6] == Text(original.config_sha256) && fields@[7] == Flag(original.cold_canary));
    assert(fields@[9] == Text(original.uri) && fields@[10] == Number(original.cpu_millis as u64)
        && fields@[11] == Number(original.memory_mib as u64));
}

pub fn check_native_policy_projection(policy: &HomeVolumePolicy) {
    let mut fields = Vec::new();
    append_native_policy_projection(&mut fields, policy);
    let ghost supported_mode = match policy.mode {
        HomeVolumeMode::LegacySnapshot => fields@[0] == Number(0),
        HomeVolumeMode::NativeVctEmptyV1 => fields@[0] == Number(1),
        HomeVolumeMode::NativeVctFullHomeV2 => fields@[0] == Number(2),
    };
    assert(fields@.len() == 5 && supported_mode && fields@[2] == Number(policy.capacity_gib as u64)); // checks native_policy_projection_rule with retained_native_request_client::check_native_policy_projection in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    assert(retained_text(fields@[1], policy.storage_class@));
    assert(retained_text(fields@[3], policy.template_name@));
    assert(retained_text(fields@[4], policy.template_generation@));
}

pub fn check_native_home_projection(request: &HomeVolumeRequest) {
    let mut fields = Vec::new();
    fields.push(Absent);
    append_native_home_projection(&mut fields, request);
    assert(fields@.len() == 9 || fields@.len() == 10);
    assert(fields@.take(1) =~= seq![Absent]);
    assert(fields@[0] == fields@.take(1)[0]);
    assert(fields@[0] is Absent && retained_text(fields@[1], request.volume_id@) && retained_text(fields@[2], request.sandbox_id@)); // checks native_home_projection_rule with retained_native_request_client::check_native_home_projection in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    assert(match &request.scope {
        None => fields@.len() == 9 && fields@[8] is Absent,
        Some(scope) => fields@.len() == 10 && fields@[8] is Present
            && retained_text(fields@[9], volume_scope_text(scope)),
    });
}

pub fn check_native_pod_prefix(account: &str, class: Option<&str>, secrets: &[String]) {
    let mut fields = Vec::new();
    fields.push(Flag(true));
    append_native_pod_prefix(&mut fields, account, class, secrets);
    let ghost start = if class is Some { 5int } else { 4int };
    let ghost expected = match class {
        None => seq![Flag(true), Text(account), Absent, Count(secrets.len())],
        Some(value) => seq![Flag(true), Text(account), Present, Text(value), Count(secrets.len())],
    };
    assert(expected.len() == start);
    assert(fields@.take(start) =~= expected);
    assert(fields@[0] == expected[0] && fields@[1] == expected[1]);
    assert(fields@[start - 1] == expected[start - 1]);
    assert(fields@[2] == expected[2]);
    assert(class is Some ==> fields@[3] == expected[3]);
    assert(fields@.len() == start + secrets.len()
        && fields@[0] == Flag(true)
        && retained_text(fields@[1], account@)
        && fields@[start - 1] == Count(secrets.len()));
    assert(forall|i: int| 0 <= i < secrets.len() ==> retained_text(#[trigger] fields@[start + i], secrets@[i]@)); // checks native_pod_prefix_rule with retained_native_request_client::check_native_pod_prefix in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    assert(match class {
        None => fields@[2] is Absent,
        Some(value) => fields@[2] is Present
            && retained_text(fields@[3], value@),
    });
    let mut empty = Vec::new();
    let no_secrets = Vec::<String>::new();
    append_native_pod_prefix(&mut empty, "account", None, no_secrets.as_slice());
    assert(no_secrets@.len() == 0);
    assert(empty@.len() == 3);
    assert(empty@.take(3) =~= seq![Text("account"), Absent, Count(0)]);
    assert(empty@ =~= seq![Text("account"), Absent, Count(0)]);
}

pub fn check_native_fs_group(group: Option<()>) {
    let mut fields = Vec::new();
    fields.push(Count(3));
    append_native_fs_group(&mut fields, group);
    assert(fields@[0] == Count(3) && (group is None ==> fields@.len() == 2 && fields@[1] is Absent) && (group is Some ==> fields@.len() == 3 && fields@[1] is Present && fields@[2] == Number(0))); // checks native_fs_group_rule with retained_native_request_client::check_native_fs_group in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    let mut inherited = Vec::new();
    append_native_fs_group(&mut inherited, None);
    let mut explicit = Vec::new();
    append_native_fs_group(&mut explicit, Some(()));
    assert(inherited@ =~= seq![Absent] && explicit@ =~= seq![Present, Number(0)]);
}

pub fn check_native_request_encoding(parts: NativeRequestParts<'_>) {
    let ghost original = parts;
    let mut labels = Vec::new();
    labels.push(Count(1));
    labels.push(Text("label"));
    labels.push(Text("value"));
    let ghost label_fields = labels@;
    let fields = encode_native_request(parts, labels, None);
    assert(exists |header, image, template, pod, network, group| #[trigger] native_request_segments(&original, label_fields, None, header, image, template, pod, network, group, fields@)); // checks native_request_encoding with retained_native_request_client::check_native_request_encoding in boundary::retained_native_identity::request_fields_preserve_all_tags_and_original_values
    proof {
        let (header, image, template, pod, network, group) = choose |header: Seq<ClaimField>, image: Seq<ClaimField>, template: Seq<ClaimField>, pod: Seq<ClaimField>, network: Seq<ClaimField>, group: Seq<ClaimField>|
            #[trigger] native_request_segments(&original, label_fields, None, header, image, template, pod, network, group, fields@);
        assert(native_request_segments(&original, label_fields, None, header, image, template, pod, network, group, fields@));
        assert(header.len() == 11);
        assert(label_fields =~= seq![Count(1usize), Text("label"), Text("value")]);
        assert(image.len() == 14);
        assert(image[11] == Count(1));
        assert(template[11] == image[11]);
        let pod_prefix = cma_sandbox_adapter::retained_native_request::native_pod_prefix(
            template, original.service_account, original.runtime_class, original.image_pull_secrets.len());
        assert(pod_prefix.take(template.len() as int) =~= template);
        assert(pod.take(pod_prefix.len() as int) =~= pod_prefix);
        assert(pod[11] == template[11]);
        assert(network[11] == pod[11]);
        assert(group[11] == network[11]);
        assert(fields@[11] == group[11]);
    }
    assert(fields@.len() > 11 && fields@[11] == Count(1));
}

}
