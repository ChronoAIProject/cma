verus! {

pub open spec fn gateway_address_plan_rule(
    base: Option<String>, public: Option<String>, has_api_address: bool, alias_count: usize,
    binding_enabled: bool, reset_enabled: bool, plan: GatewayAddressPlan,
) -> bool {
    let have_base = base is Some && base->0@.len() > 0;
    let have_public = public is Some && public->0@.len() > 0;
    let disabled = !have_base && !have_public && !has_api_address && alias_count == 0
        && !binding_enabled && !reset_enabled;
    match plan {
        GatewayAddressPlan::Disabled => disabled,
        GatewayAddressPlan::Configured { base: selected_base, public: selected_public } =>
            have_base && have_public && selected_base@ == base->0@ && selected_public@ == public->0@,
        GatewayAddressPlan::Refused => !disabled && !(have_base && have_public),
    }
}

pub open spec fn gateway_path_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn gateway_api_path_rule(path: Seq<u8>, valid: bool) -> bool {
    valid == (path.len() >= 1 && path[0] == 47 && (path.len() == 1 || (
        path[path.len() - 1] != 47 && forall|i: int| 1 <= i < path.len()
            ==> gateway_path_byte(#[trigger] path[i]) || (path[i] == 47 && path[i - 1] != 47)
    )))
}

pub open spec fn gateway_serialized_base_rule(raw: Seq<u8>, serialized: Seq<u8>, valid: bool) -> bool {
    valid == (raw.len() > 0 && raw[raw.len() - 1] != 47
        && crate::access_config_decision::starts_with_bytes(serialized, raw)
        && (forall|i: int| raw.len() <= i < serialized.len() ==> #[trigger] serialized[i] == 47))
}

pub open spec fn gateway_public_api_base_rule(
    raw: Seq<u8>,
    serialized: Seq<u8>,
    parts: &EndpointParts<'_>,
    host: Option<GatewayHost<'_>>,
    path: Seq<u8>,
    valid: bool,
) -> bool {
    let loopback = match host {
        Some(GatewayHost::Domain(name)) => name@ == "localhost"@,
        Some(GatewayHost::V4(bits)) => 0x7f00_0000 <= bits <= 0x7fff_ffff,
        Some(GatewayHost::V6(bits)) => bits == 1,
        None => false,
    };
    let scheme_allowed = host.is_some()
        && (parts.scheme@ == "https"@ || (parts.scheme@ == "http"@ && loopback));
    valid == (scheme_allowed && parts.username@.len() == 0 && !parts.password_present
        && !parts.query_present && !parts.fragment_present
        && raw.len() <= 2_048 && gateway_serialized_base_rule(raw, serialized, true)
        && gateway_api_path_rule(path, true))
}

pub open spec fn gateway_origin_end_rule(origin: Seq<u8>, end: usize) -> bool {
    end <= origin.len()
        && (end == 0 || origin[end as int - 1] != 47)
        && (forall|i: int| end <= i < origin.len() ==> #[trigger] origin[i] == 47)
}
}
