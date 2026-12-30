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
}
