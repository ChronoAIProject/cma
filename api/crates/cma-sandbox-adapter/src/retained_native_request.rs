//! Lossless field encoding for the native Claim request.

use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest};
use cma_sandbox_contract::native_authority::ClaimField::{
    self, Absent, Count, Flag, Number, Present, Signed, Text,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_native_request_spec.rs");

// Rule — Write one tag for the presence or absence of the original field.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures native_field_presence_rule(old(fields)@, present, final(fields)@)))]
pub fn append_native_field_presence(fields: &mut Vec<ClaimField<'_>>, present: bool) {
    fields.push(if present { Present } else { Absent });
}

// Rule — Record the exact cardinality before the ordered child fields.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures native_field_count_rule(old(fields)@, count, final(fields)@)))]
pub fn append_native_field_count(fields: &mut Vec<ClaimField<'_>>, count: usize) {
    fields.push(Count(count));
}

// Rule — Keep each ordered label key with its original value.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures native_label_pair_rule(old(fields)@, key, value, final(fields)@)))]
pub fn append_native_label_pair<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    key: &'a str,
    value: &'a str,
) {
    fields.push(Text(key));
    fields.push(Text(value));
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedPort<'a> {
    Number(i32),
    Name(&'a str),
}

// Rule — Preserve the separate optional end, tagged start and protocol fields.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures native_port_fields_rule(old(fields)@, end, start, protocol, final(fields)@)))]
pub fn append_native_port<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    end: Option<i32>,
    start: Option<RetainedPort<'a>>,
    protocol: Option<&'a str>,
) {
    append_native_field_presence(fields, end.is_some());
    if let Some(end) = end {
        fields.push(Signed(end));
    }
    append_native_field_presence(fields, start.is_some());
    if let Some(start) = start {
        fields.push(match start {
            RetainedPort::Number(number) => Signed(number),
            RetainedPort::Name(name) => Text(name),
        });
    }
    append_native_field_presence(fields, protocol.is_some());
    if let Some(protocol) = protocol {
        fields.push(Text(protocol));
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeRequestHeader<'a> {
    pub runtime_generation: u64,
    pub name: &'a str,
    pub uid: &'a str,
    pub template_name: &'a str,
    pub template_uid: &'a str,
    pub config_sha256: &'a str,
    pub cold_canary: bool,
    pub generation: u64,
    pub uri: &'a str,
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

// Rule — Keep the original ordered identities and distinguish the two generations.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures native_request_fields_rule(old(fields)@, header, final(fields)@)
))]
pub fn append_native_request_fields<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    header: NativeRequestHeader<'a>,
) {
    fields.push(Number(header.runtime_generation));
    fields.push(Text(header.name));
    fields.push(Text(header.uid));
    fields.push(Text(header.template_name));
    fields.push(Text(header.template_uid));
    fields.push(Text(header.config_sha256));
    fields.push(Flag(header.cold_canary));
    fields.push(Number(header.generation));
    fields.push(Text(header.uri));
    fields.push(Number(u64::from(header.cpu_millis)));
    fields.push(Number(u64::from(header.memory_mib)));
}

// Rule — Preserve the existing three mode tags and the entire retained storage policy.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures native_policy_projection_rule(old(fields)@, policy, final(fields)@)
))]
pub fn append_native_policy_projection<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    policy: &'a HomeVolumePolicy,
) {
    let mode = match policy.mode {
        HomeVolumeMode::LegacySnapshot => 0,
        HomeVolumeMode::NativeVctEmptyV1 => 1,
        HomeVolumeMode::NativeVctFullHomeV2 => 2,
    };
    fields.push(Number(mode));
    fields.push(Text(policy.storage_class.as_str()));
    fields.push(Number(u64::from(policy.capacity_gib)));
    fields.push(Text(policy.template_name.as_str()));
    fields.push(Text(policy.template_generation.as_str()));
}

// Rule — Preserve the account, optional class and the ordered pull secrets before network policy.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures native_pod_prefix_rule(old(fields)@, account, class, secrets@, final(fields)@)
))]
pub fn append_native_pod_prefix<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    account: &'a str,
    class: Option<&'a str>,
    secrets: &'a [String],
) {
    fields.push(Text(account));
    match class {
        None => fields.push(Absent),
        Some(value) => {
            fields.push(Present);
            fields.push(Text(value));
        }
    }
    fields.push(Count(secrets.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost prefix = fields@;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= secrets.len(),
            prefix =~= native_pod_prefix(old(fields)@, account, class, secrets.len()),
            fields@.len() == prefix.len() + index,
            fields@.take(prefix.len() as int) =~= prefix,
            forall|i: int| 0 <= i < index ==>
                policy_text(#[trigger] fields@[prefix.len() + i], secrets@[i]@),
        decreases secrets.len() - index,
    ))]
    while index < secrets.len() {
        fields.push(Text(secrets[index].as_str()));
        index += 1;
    }
}

// Rule — Keep the historical default distinct from the explicit single supported FS group mode.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures native_fs_group_rule(old(fields)@, group, final(fields)@)
))]
pub fn append_native_fs_group<'a>(fields: &mut Vec<ClaimField<'a>>, group: Option<()>) {
    match group {
        None => fields.push(Absent),
        Some(()) => {
            fields.push(Present);
            fields.push(Number(0));
        }
    }
}

// Rule — Keep the original volume, Sandbox, allocated policy and optional scope together.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures native_home_projection_rule(old(fields)@, request, final(fields)@)
))]
pub fn append_native_home_projection<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    request: &'a HomeVolumeRequest,
) {
    fields.push(Text(request.volume_id.as_str()));
    fields.push(Text(request.sandbox_id.as_str()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let start = old(fields)@.len() as int;
        assert(policy_text(fields@[start], request.volume_id@));
        assert(policy_text(fields@[start + 1], request.sandbox_id@));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost allocation = fields@; }
    append_native_policy_projection(fields, &request.policy);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let start = old(fields)@.len() as int;
        assert(fields@.len() == start + 7);
        assert(fields@.take(start + 2) =~= allocation);
        assert(native_policy_projection_rule(allocation, &request.policy, fields@));
        assert(fields@.take(start) =~= old(fields)@);
        assert(fields@[start] == allocation[start]);
        assert(fields@[start + 1] == allocation[start + 1]);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost with_policy = fields@; }
    match &request.scope {
        Some(scope) => {
            fields.push(Present);
            fields.push(Text(scope.as_str()));
        }
        None => fields.push(Absent),
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let start = old(fields)@.len() as int;
        let stop = start + 7;
        assert(fields@.take(start) =~= old(fields)@);
        assert(fields@.take(stop) =~= with_policy);
        assert(fields@[start] == allocation[start]);
        assert(fields@[start + 1] == allocation[start + 1]);
        assert(native_policy_projection_rule(fields@.take(start + 2), &request.policy, fields@.take(stop)));
    }
}
