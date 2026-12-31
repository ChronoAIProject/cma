//! Authority decisions over decoded credential evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_claims_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const AMBIENT_MASK: u32 = 0x00ff;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PERSONAL_MASK: u32 = 0x07ff;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const COMMAND_MASK: u32 = 0x000f_ffff;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    #[default]
    Other,
    Access,
    RestrictedAmbient,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct JwtClaims {
    pub token_type: TokenType,
    pub restricted: u32,
}

impl JwtClaims {
    // Rule — Ambient identity allows only token kinds that can act directly, with none of the relay claim flags.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ambient_claims_rule(self, result)))]
    pub fn permits_ambient(&self) -> bool {
        let restricted = self.restricted;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(((restricted & 255u32) == 0) == (restricted % 256u32 == 0)) by(bit_vector);
        }
        !matches!(self.token_type, TokenType::RestrictedAmbient) && (restricted & AMBIENT_MASK) == 0
    }

    // Rule — Personal identity also excludes service, delegated and actor claims.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures personal_claims_rule(self, result)))]
    pub fn permits_personal(&self) -> bool {
        let restricted = self.restricted;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(((restricted & 2047u32) == 0) == (restricted % 2048u32 == 0)) by(bit_vector);
        }
        !matches!(self.token_type, TokenType::RestrictedAmbient)
            && (restricted & PERSONAL_MASK) == 0
    }

    // Rule — Independent commands require an access token with no custody, delegation or resource restriction claims.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_claims_rule(self, result)))]
    pub fn permits_independent_commands(&self) -> bool {
        let restricted = self.restricted;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(((restricted & 1048575u32) == 0) == (restricted % 1048576u32 == 0)) by(bit_vector);
        }
        matches!(self.token_type, TokenType::Access) && (restricted & COMMAND_MASK) == 0
    }
}

// Rule — Map each recognized restriction name to its exact flag and how it treats an explicit false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_slot_rule(key, result)))]
pub fn claim_bit(key: &str) -> Option<(u32, bool)> {
    if key == "relay" {
        Some((0, true))
    } else if key == "nyx_request" {
        Some((1, false))
    } else if key == "relay_api_key_id" {
        Some((2, false))
    } else if key == "relay_api_key_name" {
        Some((3, false))
    } else if key == "relay_allowed_service_ids" {
        Some((4, false))
    } else if key == "relay_allowed_node_ids" {
        Some((5, false))
    } else if key == "relay_allow_all_services" {
        Some((6, false))
    } else if key == "relay_allow_all_nodes" {
        Some((7, false))
    } else if key == "sa" {
        Some((8, true))
    } else if key == "delegated" {
        Some((9, true))
    } else if key == "act" {
        Some((10, false))
    } else if key == "cnf" {
        Some((11, false))
    } else if key == "resources" {
        Some((12, false))
    } else if key == "resource" {
        Some((13, false))
    } else if key == "allowed_service_ids" {
        Some((14, false))
    } else if key == "allowed_node_ids" {
        Some((15, false))
    } else if key == "allow_all_services" {
        Some((16, false))
    } else if key == "allow_all_nodes" {
        Some((17, false))
    } else if key == "api_key_id" {
        Some((18, false))
    } else if key == "assistant_forward" {
        Some((19, false))
    } else {
        None
    }
}

// Rule — Classify parsed token types by the authority they can represent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_type_rule(value, result)))]
pub fn classify_token_type(value: Option<&str>) -> TokenType {
    let Some(name) = value else {
        return TokenType::Other;
    };
    if name == "access" {
        TokenType::Access
    } else if name == "relay_reply" || name == "relay_callback" || name == "resource_request" {
        TokenType::RestrictedAmbient
    } else {
        TokenType::Other
    }
}

// Rule — A decoded occurrence replaces exactly its claim flag. Null clears a flag, and false
// clears only the flags whose claims accept an explicit false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_update_rule(previous, bit, allows_false, absent, explicit_false, result)))]
pub fn update_claim_flags(
    previous: u32,
    bit: u32,
    allows_false: bool,
    absent: bool,
    explicit_false: bool,
) -> u32 {
    if bit >= u32::BITS {
        return previous;
    }
    let mask = 1u32 << bit;
    let restricted = !(absent || allows_false && explicit_false);
    let updated = if restricted {
        previous | mask
    } else {
        previous & !mask
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |index: u32| index < 32 implies
            #[trigger] flag_at(updated, index) == if index == bit { restricted as u32 } else { flag_at(previous, index) }
        by {
            assert(
                ((updated >> index) & 1u32)
                    == if index == bit { restricted as u32 } else { (previous >> index) & 1u32 }
            ) by(bit_vector)
                requires bit < 32, index < 32, mask == 1u32 << bit,
                    updated == if restricted { previous | mask } else { previous & !mask };
        }
    }
    updated
}

// Rule — One Authorization value has the Bearer scheme and carries exactly one visible credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_header_rule(value@, duplicate, result),
))]
pub fn bearer_header_is_valid(value: &[u8], duplicate: bool) -> bool {
    if duplicate
        || value.len() < 8
        || !matches!(value[0], b'B' | b'b')
        || !matches!(value[1], b'E' | b'e')
        || !matches!(value[2], b'A' | b'a')
        || !matches!(value[3], b'R' | b'r')
        || !matches!(value[4], b'E' | b'e')
        || !matches!(value[5], b'R' | b'r')
        || value[6] != b' '
    {
        return false;
    }
    let mut index = 7;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            !duplicate,
            bearer_prefix(value@),
            7 <= index <= value.len(),
            forall|i: int| 7 <= i < index ==> 33 <= #[trigger] value@[i] <= 126,
        decreases value.len() - index,
    ))]
    while index < value.len() {
        // RFC 9110 §5.5 defines VCHAR as visible ASCII; this credential permits only VCHAR.
        if !(b'!'..=b'~').contains(&value[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only the full parsed NyxID request-proof label identifies a request-proof token.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures request_proof_type_rule(value, result),
))]
pub fn request_proof_type(value: Option<&str>) -> bool {
    match value {
        Some(label) => label == "nyxid-resource-request+jwt",
        None => false,
    }
}

// Rule — A compact token has exactly two dots; return the two original split positions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credential_parts_rule(bytes@, result),
))]
pub fn credential_parts(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut first: Option<usize> = None;
    let mut second: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(),
            first matches Some(a) ==> a < index && bytes@[a as int] == b'.',
            second matches Some(b) ==> first matches Some(a) && a < b < index
                && bytes@[b as int] == b'.',
            forall|i: int| 0 <= i < index && #[trigger] bytes@[i] == b'.' ==>
                first == Some(i as usize) || second == Some(i as usize),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == b'.' {
            if second.is_some() {
                return None;
            }
            if first.is_some() {
                second = Some(index);
            } else {
                first = Some(index);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if first.is_none() || second.is_none() {
            assert forall|a: int, b: int| !has_two_credential_dots(bytes@, a, b) by {
                if has_two_credential_dots(bytes@, a, b) {
                    assert(bytes@[a] == b'.' && bytes@[b] == b'.');
                    assert(first == Some(a as usize) || second == Some(a as usize));
                    assert(first == Some(b as usize) || second == Some(b as usize));
                }
            }
        }
    }
    Some((first?, second?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BearerPurpose {
    Ambient,
    Personal,
    IndependentCommand,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BearerDecodePlan {
    Refuse,
    AgentKey,
    Inspect,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_BEARER_LEN: usize = 64 * 1024;

// Rule — Limit all parsed credentials to 64 KiB. Independent commands send Agent keys to service introspection.
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus verifies the byte slice length"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_decode_plan_rule(purpose, token, result),
))]
pub fn bearer_decode_plan(purpose: BearerPurpose, token: &str) -> BearerDecodePlan {
    if token.as_bytes().len() > MAX_BEARER_LEN {
        BearerDecodePlan::Refuse
    } else if matches!(purpose, BearerPurpose::IndependentCommand)
        && crate::rules::is_agent_key(token)
    {
        BearerDecodePlan::AgentKey
    } else {
        BearerDecodePlan::Inspect
    }
}

/// The observed credential metadata, whose authority is checked separately by the provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParsedBearer {
    Opaque,
    RequestProof,
    UnreadableClaims,
    Claims(JwtClaims),
}

// Rule — Forward only the credential classes eligible for the requested authority.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures bearer_metadata_rule(purpose, evidence, allowed),
))]
pub fn bearer_metadata_allowed(purpose: BearerPurpose, evidence: &ParsedBearer) -> bool {
    match evidence {
        ParsedBearer::RequestProof => false,
        ParsedBearer::Opaque => !matches!(purpose, BearerPurpose::IndependentCommand),
        ParsedBearer::UnreadableClaims => matches!(purpose, BearerPurpose::Ambient),
        ParsedBearer::Claims(claims) => match purpose {
            BearerPurpose::Ambient => claims.permits_ambient(),
            BearerPurpose::Personal => claims.permits_personal(),
            BearerPurpose::IndependentCommand => claims.permits_independent_commands(),
        },
    }
}

/// How a verified credential will be consumed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BearerUse {
    Request,
    Read,
    Poll,
    Profile,
    Submission,
}

// Rule — Only profile checks have an independent verification digest domain.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_flight_domain_rule(usage, result),
))]
pub fn bearer_flight_domain(usage: BearerUse) -> &'static str {
    match usage {
        BearerUse::Profile => "independent-bearer-profile-verification",
        BearerUse::Request | BearerUse::Read | BearerUse::Poll | BearerUse::Submission => {
            "independent-bearer-verification"
        }
    }
}

/// How a verification flight is admitted and timed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct BearerFlightPlan {
    pub paced: bool,
    pub two_checks: bool,
    pub signal_submission: bool,
    pub reuse_caller_start: bool,
}

// Rule — Pace noninteractive checks, reserve two provider checks for profile or submission,
// and retain the interactive caller's start only when the whole provider window is available.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_flight_plan_rule(usage, need_profile, budget, provider_budget, result),
))]
pub fn bearer_flight_plan(
    usage: BearerUse,
    need_profile: bool,
    budget: u128,
    provider_budget: u128,
) -> BearerFlightPlan {
    let paced = !matches!(usage, BearerUse::Request);
    let submission = matches!(usage, BearerUse::Submission);
    BearerFlightPlan {
        paced,
        two_checks: need_profile || submission,
        signal_submission: submission,
        reuse_caller_start: !paced && budget == provider_budget,
    }
}

// Rule — Only polling may reuse a local verification receipt without making a fresh provider check.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_poll_reuse_rule(usage, result),
))]
pub fn bearer_may_poll_locally(usage: BearerUse) -> bool {
    matches!(usage, BearerUse::Poll)
}

/// Cache publication after a successful live verification.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BearerPollReceipt {
    Leave,
    PublishWithReadKey,
    PublishWithCurrentKey,
}

// Rule — Only the leader of a request without explicit metadata seeds a polling receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_poll_receipt_rule(has_metadata, role, usage, result),
))]
pub fn bearer_poll_receipt(has_metadata: bool, role: &str, usage: BearerUse) -> BearerPollReceipt {
    if has_metadata || role != "led" {
        BearerPollReceipt::Leave
    } else if matches!(usage, BearerUse::Profile) {
        BearerPollReceipt::PublishWithReadKey
    } else {
        BearerPollReceipt::PublishWithCurrentKey
    }
}

// Rule — Reused authority carries the exact digest for this requested credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_receipt_key_rule(retained, candidate, result),
))]
pub fn bearer_receipt_key_matches(retained: &[u8; 32], candidate: &[u8; 32]) -> bool {
    retained == candidate
}

// Rule — A request can reuse an observed receipt only when it carries the exact requested credential key.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures command_receipt_candidate_rule(selected, observed, matches),
))]
pub fn command_receipt_candidate(selected: &[u8; 32], observed: Option<&[u8; 32]>) -> bool {
    match observed {
        Some(actual) => bearer_receipt_key_matches(actual, selected),
        None => false,
    }
}

/// Evidence remains owned by the request while it returns the selected outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ScopedReceiptResult<T, R> {
    pub value: T,
    pub receipts: Vec<R>,
    pub publish: bool,
}

// Rule — Publish the original operation output and receipts only when no retained receipt failed rechecking.
#[cfg_attr(verus_keep_ghost, verus_spec(publication =>
    ensures receipt_scope_publication_rule(output, receipts@, first_failure, publication),
))]
pub fn scope_receipt_publication<T, R>(
    output: T,
    receipts: Vec<R>,
    first_failure: Option<usize>,
) -> ScopedReceiptResult<T, R> {
    ScopedReceiptResult {
        value: output,
        receipts,
        publish: first_failure.is_none(),
    }
}

// Rule — A missing expiry stays unbounded and an elapsed wall-clock observation refuses the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures verification_remaining_rule(observed, result),
))]
pub fn verification_remaining<T, E>(observed: Option<Result<T, E>>) -> Result<Option<T>, E> {
    match observed {
        None => Ok(None),
        Some(Ok(remaining)) => Ok(Some(remaining)),
        Some(Err(error)) => Err(error),
    }
}
