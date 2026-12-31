use cma_runtime_wire::agent_process_identity::{AgentProcessAction, unsigned_decimal_text, parse_decimal, parse_process_id, decimal_bytes_value, decimal_chars_value, unsigned_decimal_representation, unsigned_decimal_text_rule};
use cma_runtime_wire::agent_skill_install::*;
use cma_runtime_wire::agent_sandbox::pool::home_origin::{encode_claim_name, claim_name_from_digest};
use cma_runtime_wire::byte_sink::{framed_u64, be_u64};
use cma_runtime_wire::hosted::acp_inbound::encode_permission_locator;
use cma_runtime_wire::prompt_identity::{encode_prompt_identity, prompt_identity_from_digest};

verus! {

pub fn check_skill_receipt_copy(request: &AgentSkillInstallRequest) {
    let receipt = AgentSkillInstallReceipt::from_request(request);
    assert(receipt.operation_id@ == request.operation_id@ && receipt.request_sha256@ == request.request_sha256@ && receipt.agent_id.0@ == request.agent_id.0@ && receipt.skill_id@ == request.skill.id@ && receipt.archive_sha256@ == request.skill.archive_sha256@); // checks skill_receipt_copy_rule with check_skill_receipt_copy in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

proof fn decimal_representation_is_canonical(value: u64)
    ensures unsigned_decimal_text_rule(value, unsigned_decimal_representation(value)),
    decreases value,
{
    let chars = unsigned_decimal_representation(value);
    reveal_with_fuel(decimal_chars_value, 2);
    if value < 10 {
        assert(chars.drop_last() =~= Seq::<char>::empty());
        assert(chars.last() as int == 48 + value);
    } else {
        let quotient = value / 10;
        let prefix = unsigned_decimal_representation(quotient);
        decimal_representation_is_canonical(quotient);
        assert(chars.drop_last() =~= prefix);
        if prefix.len() == 1 && prefix[0] == '0' {
            assert(prefix.drop_last() =~= Seq::<char>::empty());
            assert(decimal_chars_value(prefix) == 0);
        }
    }
}

pub fn check_decimal_text() {
    let text = unsigned_decimal_text(9);
    assert(text@ =~= seq!['9']); // checks decimal_text_encoding with check_decimal_text in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_decimal_bytes(bytes: &[u8]) {
    let actual = parse_decimal(bytes);
    let ghost correct = bytes@.len() > 0 && bytes@[0] != 48
        && forall |i: int| 0 <= i < bytes@.len() ==> 48 <= #[trigger] bytes@[i] <= 57;
    let ghost value = decimal_bytes_value(bytes@);
    assert(actual == if correct && 1 < value <= u64::MAX { Some(value as u64) } else { None }); // checks decimal_successor_rule with check_decimal_bytes in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_action_label(action: AgentProcessAction, slot: &str) {
    let prefix = action.prefix(slot);
    let ghost expected = "agent:"@ + slot@ + ":"@ + (if action is Open { "open"@ } else { "close"@ }) + ":"@;
    assert(prefix@ == expected); // checks process_prefix_rule with check_action_label in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_action_first(action: AgentProcessAction, slot: &str) {
    let identity = action.operation_id(slot, 1);
    let prefix = action.prefix(slot);
    assert(identity@ == prefix@ + "v1"@); // checks process_operation_id_rule with check_action_first in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_parsed_process_id(prefix: &[u8], id: &[u8]) {
    let actual = parse_process_id(prefix, id);
    let ghost tail = id@.skip(prefix@.len() as int);
    let ghost valid_prefix = id@.len() <= 256 && prefix@.len() <= id@.len()
        && id@.take(prefix@.len() as int) == prefix@;
    let ghost initial = tail.len() == 2 && tail[0] == 118 && tail[1] == 49;
    assert(!valid_prefix && actual.is_none() || valid_prefix && (actual == Some(1)) == initial); // checks parse_process_id_rule with check_parsed_process_id in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_process_incarnation(action: AgentProcessAction, slot: &str, operation: &str) {
    let actual = action.incarnation(slot, operation);
    let prefix = action.prefix(slot);
    let expected = parse_process_id(prefix.as_str().as_bytes(), operation.as_bytes());
    assert(actual == expected); // checks process_incarnation_rule with check_process_incarnation in prompt_identity::process_identity_handles_decimal_edges
}

pub fn check_permission_frame(sink: &mut impl ByteSink, locator: &str) {
    let ghost before = sink.written();
    encode_permission_locator(sink, locator);
    assert(sink.written() =~= before + b"chrono-hosted-permission-v1\0"@ + locator.spec_bytes()); // checks permission_locator_encoding with check_permission_frame in prompt_identity::retained_request_identity_digests_match_literal_fixtures
}

proof fn permission_frames_preserve_each_locator(
    before: Seq<u8>, first: Seq<u8>, second: Seq<u8>, left: Seq<u8>, right: Seq<u8>,
)
    requires
        cma_runtime_wire::hosted::acp_inbound::permission_locator_encoding(before, first, left),
        cma_runtime_wire::hosted::acp_inbound::permission_locator_encoding(before, second, right),
        left != right,
    ensures first != second,
{
    let start = (before.len() + b"chrono-hosted-permission-v1\0"@.len()) as int;
    assert(first.skip(start) =~= left);
    assert(second.skip(start) =~= right);
}

pub fn check_prompt_frame(sink: &mut impl ByteSink, conversation: &str, generation: u64, turn: u64) {
    let ghost before = sink.written();
    encode_prompt_identity(sink, conversation, generation, turn);
    assert(sink.written() == before + b"cma-native-prompt-v1\0"@ + framed_u64(conversation.spec_bytes()) + be_u64(generation) + be_u64(turn)); // checks prompt_identity_encoding with check_prompt_frame in prompt_identity::retained_request_identity_digests_match_literal_fixtures
}

proof fn prompt_frames_distinguish_conversation_bytes(
    before: Seq<u8>, first: Seq<u8>, second: Seq<u8>, left: Seq<u8>, right: Seq<u8>,
    generation: u64, turn: u64,
)
    requires
        cma_runtime_wire::prompt_identity::prompt_identity_encoding(before, first, left, generation, turn),
        cma_runtime_wire::prompt_identity::prompt_identity_encoding(before, second, right, generation, turn),
        left != right,
    ensures first != second,
{
    let start = (before.len() + b"cma-native-prompt-v1\0"@.len() + 8) as int;
    assert(first.len() == start + left.len() + 16);
    assert(second.len() == start + right.len() + 16);
    if first == second {
        assert(first.subrange(start, start + left.len()) =~= left);
        assert(second.subrange(start, start + right.len()) =~= right);
    }
}

pub fn check_prompt_digest(bytes: &[u8; 32]) {
    let identity = prompt_identity_from_digest(bytes);
    let text = identity.as_str();
    proof! { reveal_strlit("cma-prompt-v1-"); }
    assert(text@.len() == 78 && text@.take(14) =~= "cma-prompt-v1-"@); // checks prompt_digest_text_rule with check_prompt_digest in prompt_identity::retained_request_identity_digests_match_literal_fixtures
}

pub fn check_claim_frame(sink: &mut impl ByteSink, deployment: &str, sandbox: &str, generation: &str) {
    let ghost before = sink.written();
    encode_claim_name(sink, deployment, sandbox, generation);
    assert(sink.written() == before + b"cma:v2:pool-claim:"@ + framed_u64(deployment.spec_bytes()) + framed_u64(sandbox.spec_bytes()) + framed_u64(generation.spec_bytes())); // checks claim_name_encoding with check_claim_frame in prompt_identity::retained_request_identity_digests_match_literal_fixtures
}

proof fn claim_frames_distinguish_deployment_bytes(
    before: Seq<u8>, first: Seq<u8>, second: Seq<u8>, left: Seq<u8>, right: Seq<u8>,
    sandbox: Seq<u8>, generation: Seq<u8>,
)
    requires
        cma_runtime_wire::agent_sandbox::pool::home_origin::claim_name_encoding(before, first, left, sandbox, generation),
        cma_runtime_wire::agent_sandbox::pool::home_origin::claim_name_encoding(before, second, right, sandbox, generation),
        left != right,
    ensures first != second,
{
    let start = (before.len() + b"cma:v2:pool-claim:"@.len() + 8) as int;
    let remainder = framed_u64(sandbox).len() + framed_u64(generation).len();
    assert(first.len() == start + left.len() + remainder);
    assert(second.len() == start + right.len() + remainder);
    if first == second {
        assert(first.subrange(start, start + left.len()) =~= left);
        assert(second.subrange(start, start + right.len()) =~= right);
    }
}

pub fn check_claim_digest(bytes: &[u8; 32]) {
    let text = claim_name_from_digest(bytes);
    proof! { reveal_strlit("cma-claim-"); }
    assert(text@.len() == 58 && text@.take(10) =~= "cma-claim-"@); // checks claim_digest_text_rule with check_claim_digest in prompt_identity::retained_request_identity_digests_match_literal_fixtures
}

pub fn check_skill_receipt(receipt: &AgentSkillInstallReceipt, request: &AgentSkillInstallRequest) {
    let actual = receipt.matches(request);
    assert(actual == (receipt.agent_id.0@ == request.agent_id.0@ && receipt.operation_id@ == request.operation_id@ && receipt.request_sha256@ == request.request_sha256@ && receipt.skill_id@ == request.skill.id@ && receipt.archive_sha256@ == request.skill.archive_sha256@)); // checks skill_receipt_match_rule with check_skill_receipt in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

pub fn check_install_material(request: &AgentSkillInstallRequest) {
    let actual = skill_material(request);
    assert(actual == (&request.agent_id, &request.skill.id, &request.skill.name, &request.skill.version, &request.skill.archive_sha256)); // checks skill_material_rule with check_install_material in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

pub fn check_previous_material(upgrade: &AgentSkillUpgrade) {
    let actual = upgrade_material(upgrade);
    assert(actual == (upgrade.sequence, &upgrade.previous.id, &upgrade.previous.name, &upgrade.previous.version, &upgrade.previous.archive_sha256, &upgrade.previous_receipt)); // checks upgrade_material_rule with check_previous_material in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

pub fn check_skill_frame(sink: &mut impl ByteSink, current: &[u8], previous: Option<&[u8]>) {
    let ghost before = sink.written();
    encode_install_material(sink, current, previous);
    let ghost base = before + b"chrono.agent.skill.install.v1\0"@ + current@;
    assert(sink.written() == if previous.is_some() { base + b"\0upgrade:v1\0"@ + previous.unwrap()@ } else { base }); // checks install_material_encoding with check_skill_frame in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

proof fn skill_frames_preserve_the_current_json(
    before: Seq<u8>, first: Seq<u8>, second: Seq<u8>, left: Seq<u8>, right: Seq<u8>,
    previous: Option<&[u8]>,
)
    requires
        install_material_encoding(before, first, left, previous),
        install_material_encoding(before, second, right, previous),
        left != right,
    ensures first != second,
{
    let start = (before.len() + b"chrono.agent.skill.install.v1\0"@.len()) as int;
    let remainder = match previous {
        Some(bytes) => b"\0upgrade:v1\0"@.len() + bytes@.len(),
        None => 0,
    };
    assert(first.len() == start + left.len() + remainder);
    assert(second.len() == start + right.len() + remainder);
    if first == second {
        assert(first.subrange(start, start + left.len()) =~= left);
        assert(second.subrange(start, start + right.len()) =~= right);
    }
}

pub fn check_skill_initial_operation(agent: &str, skill: &str) {
    let text = skill_operation_id(agent, skill, None);
    assert(text@ == "agent:"@ + agent@ + ":skill:"@ + skill@ + ":install:v1"@); // checks skill_operation_text_rule with check_skill_initial_operation in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

pub fn check_skill_expected_operation(request: &AgentSkillInstallRequest)
    requires request.upgrade.is_none(),
{
    let text = request.expected_operation_id();
    assert(text@ == "agent:"@ + request.agent_id.0@ + ":skill:"@ + request.skill.id@ + ":install:v1"@); // checks skill_request_operation_rule with check_skill_expected_operation in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

pub fn check_skill_upgrade_assembly(
    agent: cma_runtime_wire::AgentSlot,
    skill: cma_runtime_wire::AgentSkill,
    previous: cma_runtime_wire::AgentSkill,
    previous_receipt: Option<AgentSkillInstallReceipt>,
    sequence: u64,
) {
    let ghost expected = (agent, skill, previous, previous_receipt, sequence);
    let actual = assemble_upgrade(agent, skill, previous, previous_receipt, sequence);
    assert(actual.agent_id == expected.0 && actual.skill == expected.1 && actual.request_sha256@.len() == 0 && (match actual.upgrade { Some(upgrade) => (upgrade.previous, upgrade.previous_receipt, upgrade.sequence) == (expected.2, expected.3, expected.4), None => false })); // checks assemble_upgrade_rule with check_skill_upgrade_assembly in skill_install_selection::skill_request_sequence_selects_only_the_present_upgrade
}

pub fn check_skill_assembly(agent: cma_runtime_wire::AgentSlot, skill: cma_runtime_wire::AgentSkill, upgrade: Option<Box<AgentSkillUpgrade>>) {
    let ghost expected = (agent, skill, upgrade);
    let actual = assemble_install(agent, skill, upgrade);
    assert((actual.agent_id, actual.skill, actual.upgrade) == expected && actual.request_sha256@.len() == 0); // checks assemble_install_rule with check_skill_assembly in skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
}

}
