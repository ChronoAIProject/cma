verus! {

pub open spec fn ambient_claims_rule(claims: &JwtClaims, allowed: bool) -> bool {
    allowed == (claims.token_type != TokenType::RestrictedAmbient
        && claims.restricted % 256 == 0)
}

pub open spec fn personal_claims_rule(claims: &JwtClaims, allowed: bool) -> bool {
    allowed == (claims.token_type != TokenType::RestrictedAmbient
        && claims.restricted % 2048 == 0)
}

pub open spec fn command_claims_rule(claims: &JwtClaims, allowed: bool) -> bool {
    allowed == (claims.token_type == TokenType::Access
        && claims.restricted % 1048576 == 0)
}

pub open spec fn restriction_names() -> Seq<&'static str> {
    seq![
        "relay", "nyx_request", "relay_api_key_id", "relay_api_key_name",
        "relay_allowed_service_ids", "relay_allowed_node_ids", "relay_allow_all_services",
        "relay_allow_all_nodes", "sa", "delegated", "act", "cnf", "resources",
        "resource", "allowed_service_ids", "allowed_node_ids", "allow_all_services",
        "allow_all_nodes", "api_key_id", "assistant_forward",
    ]
}

pub open spec fn claim_accepts_false(name: &str) -> bool {
    name@ =~= "relay"@ || name@ =~= "sa"@ || name@ =~= "delegated"@
}

pub open spec fn claim_slot_rule(name: &str, slot: Option<(u32, bool)>) -> bool {
    let names = restriction_names();
    &&& forall |i: int| 0 <= i < names.len() && name@ =~= #[trigger] names[i]@
        ==> slot == Some((i as u32, claim_accepts_false(name)))
    &&& match slot {
        Some((index, allows_false)) => index < names.len()
            && name@ =~= names[index as int]@
            && allows_false == claim_accepts_false(name),
        None => forall |i: int| 0 <= i < names.len() ==> !(name@ =~= #[trigger] names[i]@),
    }
}

pub open spec fn token_type_rule(value: Option<&str>, result: TokenType) -> bool {
    let access = value is Some && value->Some_0@ =~= "access"@;
    let restricted = value is Some
        && (value->Some_0@ =~= "relay_reply"@
            || value->Some_0@ =~= "relay_callback"@
            || value->Some_0@ =~= "resource_request"@);
    ((result is Access) == access)
        && ((result is RestrictedAmbient) == restricted)
        && ((result is Other) == (!access && !restricted))
}


pub open spec fn flag_at(flags: u32, index: u32) -> u32 {
    (flags >> index) & 1u32
}

pub open spec fn claim_update_rule(
    previous: u32, bit: u32, allows_false: bool, absent: bool, explicit_false: bool, result: u32,
) -> bool {
    &&& bit >= 32 ==> result == previous
    &&& forall |index: u32| index < 32 ==> #[trigger] flag_at(result, index)
        == if index == bit { (!absent && (!explicit_false || !allows_false)) as u32 }
            else { flag_at(previous, index) }
}

pub open spec fn bearer_step_rule(length: usize, usage: BearerUse, input: BearerInput, result: BearerStep) -> bool {
    if length > 65536 {
        result is Refuse
    } else {
        match input {
            BearerInput::Unsplit => result is Split,
            BearerInput::Opaque => result is Verify,
            BearerInput::Jwt { request_proof, claims } => {
                if request_proof {
                    result is Refuse
                } else {
                    match claims {
                        None => result is Decode,
                        Some(decoded) => {
                            &&& (result is Verify || result is Refuse)
                            &&& match decoded {
                                None => (result is Verify) <==> usage is Ambient,
                                Some(c) => match usage {
                                    BearerUse::Ambient => ambient_claims_rule(c, result is Verify),
                                    BearerUse::Personal => personal_claims_rule(c, result is Verify),
                                },
                            }
                        },
                    }
                }
            },
        }
    }
}

pub open spec fn signed_person_rule(principal: SignedPrincipal, result: bool) -> bool {
    let person = principal.kind is Some && principal.kind->Some_0@ == "person"@;
    let own = principal.owner is None || principal.owner->Some_0@ == principal.subject@;
    let direct = !principal.has_key && !principal.has_agent && !principal.has_organization;
    &&& result ==> person
    &&& result ==> own
    &&& result ==> !principal.has_owner_turn
    &&& result ==> direct
    &&& person && own && !principal.has_owner_turn && direct ==> result
}

}
