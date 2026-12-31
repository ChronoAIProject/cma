use vstd::string::StringSliceAdditionalSpecFns;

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


pub open spec fn bearer_prefix(value: Seq<u8>) -> bool {
    // ASCII upper and lower case differ only by 32.
    let lower = seq![b'b', b'e', b'a', b'r', b'e', b'r'];
    let scheme = forall|i: int| 0 <= i < 6 ==>
        #[trigger] value[i] == lower[i] || value[i] as int == lower[i] as int - 32;
    value.len() >= 8 && value[6] == b' ' && scheme
}

pub open spec fn bearer_header_rule(value: Seq<u8>, duplicate: bool, valid: bool) -> bool {
    let visible = forall|i: int| 7 <= i < value.len() ==> 33 <= #[trigger] value[i] <= 126;
    valid <==> (!duplicate && bearer_prefix(value) && visible)
}

pub open spec fn request_proof_type_rule(value: Option<&str>, result: bool) -> bool {
    result <==> (value matches Some(typ) && typ@ == "nyxid-resource-request+jwt"@)
}


pub open spec fn has_two_credential_dots(bytes: Seq<u8>, first: int, second: int) -> bool {
    &&& 0 <= first < second < bytes.len()
    &&& forall|i: int| 0 <= i < bytes.len() ==>
        (#[trigger] bytes[i] == b'.') == (i == first || i == second)
}

pub open spec fn credential_parts_rule(bytes: Seq<u8>, result: Option<(usize, usize)>) -> bool {
    match result {
        Some((first, second)) => has_two_credential_dots(bytes, first as int, second as int),
        None => !(exists|first: int, second: int| has_two_credential_dots(bytes, first, second)),
    }
}


pub open spec fn bearer_decode_plan_rule(
    purpose: BearerPurpose, token: &str, result: BearerDecodePlan,
) -> bool {
    let bounded = token.spec_bytes().len() <= 65536;
    let direct_key = purpose is IndependentCommand
        && crate::rules::agent_key_prefix_rule(token.spec_bytes());
    &&& result is Refuse <==> !bounded
    &&& result is AgentKey <==> bounded && direct_key
    &&& result is Inspect <==> bounded && !direct_key
}

pub open spec fn bearer_metadata_rule(
    purpose: BearerPurpose, evidence: &ParsedBearer, allowed: bool,
) -> bool {
    let ambient = purpose is Ambient;
    let personal = purpose is Personal;
    let command = purpose is IndependentCommand;
    let allowed_claims = evidence matches ParsedBearer::Claims(claims)
        && (ambient && ambient_claims_rule(claims, true)
            || personal && personal_claims_rule(claims, true)
            || command && command_claims_rule(claims, true));
    allowed <==> (allowed_claims || (ambient || personal) && evidence is Opaque
        || ambient && evidence is UnreadableClaims)
}


pub open spec fn bearer_flight_domain_rule(usage: BearerUse, result: &str) -> bool {
    &&& usage is Profile <==> result@ == "independent-bearer-profile-verification"@
    &&& !(usage is Profile) <==> result@ == "independent-bearer-verification"@
}

pub open spec fn bearer_flight_plan_rule(
    usage: BearerUse, profile: bool, budget: u128, full: u128, plan: BearerFlightPlan,
) -> bool {
    &&& !plan.paced <==> usage is Request
    &&& !plan.two_checks <==> !profile && !(usage is Submission)
    &&& plan.signal_submission <==> usage is Submission
    &&& plan.reuse_caller_start <==> usage is Request && budget == full
}

pub open spec fn bearer_poll_reuse_rule(usage: BearerUse, reusable: bool) -> bool {
    reusable <==> usage is Poll
}

pub open spec fn bearer_poll_receipt_rule(
    metadata: bool, role: &str, usage: BearerUse, plan: BearerPollReceipt,
) -> bool {
    let can_publish = !metadata && role@ == "led"@;
    &&& plan is Leave <==> !can_publish
    &&& plan is PublishWithReadKey <==> can_publish && usage is Profile
    &&& plan is PublishWithCurrentKey <==> can_publish && !(usage is Profile)
}

pub open spec fn bearer_receipt_key_rule(
    retained: &[u8; 32], candidate: &[u8; 32], result: bool,
) -> bool {
    result <==> retained@ =~= candidate@
}


pub open spec fn command_receipt_candidate_rule(
    selected: &[u8; 32], observed: Option<&[u8; 32]>, matches: bool,
) -> bool {
    matches <==> (observed matches Some(actual) && actual@ =~= selected@)
}

pub open spec fn receipt_scope_publication_rule<T, R>(
    output: T, receipts: Seq<R>, failed: Option<usize>, publication: ScopedReceiptResult<T, R>,
) -> bool {
    &&& publication.publish <==> failed is None
    &&& publication.value == output
    &&& publication.receipts@ =~= receipts
}

pub open spec fn verification_remaining_rule<T, E>(
    observed: Option<Result<T, E>>, result: Result<Option<T>, E>,
) -> bool {
    match result {
        Ok(None) => observed is None,
        Ok(Some(remaining)) => observed matches Some(Ok(original)) && remaining == original,
        Err(error) => observed == Some(Err(error)),
    }
}

}
