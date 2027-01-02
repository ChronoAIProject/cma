use cma_ops::segment_operator_authority_rules::SegmentAccess;
use cma_ops::segment_operator_parse_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_segment_operator_role() {
    proof { reveal_strlit("audit"); reveal_strlit("gate-write"); reveal_strlit("Gate-Write"); }
    let audit = segment_operator_role("audit");
    let write = segment_operator_role("gate-write");
    let unknown = segment_operator_role("Gate-Write");
    assert((audit matches Ok(access) && access is Audit) && (write matches Ok(access) && access is GateWrite) && (unknown matches Err(error) && error@ == "unknown operator role"@)); // checks segment_operator_role_rule with segment_operator_parse_client::check_segment_operator_role in segment_operator_parse_boundary::operator_shape_preserves_owner_parser_and_original_inputs
}

pub fn check_segment_operator_database(last: &str, over: &str)
    requires
        vstd::utf8::encode_utf8(last@).len() == 63,
        forall |i:int| 0 <= i < last@.len() ==> (#[trigger] last@[i]) == 'x',
        !'x'.is_whitespace(),
        vstd::utf8::encode_utf8(over@).len() == 64,
{
    proof {
        reveal_strlit("");
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    let short = segment_operator_database(last);
    let over_limit = segment_operator_database(over);
    let empty = segment_operator_database("");
    assert(short is Ok && (over_limit matches Err(error) && error@ == "invalid database name"@) && empty is Err); // checks segment_operator_database_rule with segment_operator_parse_client::check_segment_operator_database in segment_operator_parse_boundary::operator_keeps_original_text_and_legacy_sequence_bounds
}

pub fn check_segment_operator_agent(plain: &str)
    requires plain@ =~= seq!['a'], vstd::utf8::encode_utf8(plain@) =~= seq![b'a'],
        !'a'.is_whitespace(),
{
    proof { reveal_strlit("*"); }
    let agent = segment_operator_agent(plain);
    let wildcard = segment_operator_agent("*");
    assert(agent && !wildcard); // checks segment_operator_agent_rule with segment_operator_parse_client::check_segment_operator_agent in segment_operator_parse_boundary::operator_keeps_original_text_and_legacy_sequence_bounds
}

pub fn check_segment_operator_legacy_sequence() {
    let first = segment_operator_legacy_sequence(Some(2));
    let previous = segment_operator_legacy_sequence(Some(1));
    let absent = segment_operator_legacy_sequence(None);
    assert(first == Ok(2u64) && (previous matches Err(error) && error@ == "invalid legacy answer sequence"@) && absent is Err); // checks segment_operator_legacy_sequence_rule with segment_operator_parse_client::check_segment_operator_legacy_sequence in segment_operator_parse_boundary::operator_keeps_original_text_and_legacy_sequence_bounds
}

pub fn check_segment_operator_cli_selected(operator: &str)
    requires seq![b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-']
        .is_prefix_of(vstd::utf8::encode_utf8(operator@)),
{
    let prefix = segment_operator_cli_selected(Some(operator));
    let role = segment_operator_cli_selected(Some("--print-agent-log-operator-role"));
    let absent = segment_operator_cli_selected(None);
    assert(prefix && role && !absent); // checks segment_operator_cli_selected_rule with segment_operator_parse_client::check_segment_operator_cli_selected in segment_operator_parse_boundary::operator_cli_only_uses_the_first_argument
}

pub fn check_segment_operator_shape(legacy_args: &[String])
    requires legacy_args.len() == 3,
        legacy_args@[0]@ == "--agent-log-legacy-answer-prepare"@,
        !seq![b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-', b'a', b'u', b'd', b'i', b't', b'-']
            .is_prefix_of(vstd::utf8::encode_utf8(legacy_args@[0]@)),
        legacy_args@[1]@ =~= seq!['a'],
        vstd::utf8::encode_utf8(legacy_args@[1]@) =~= seq![b'a'],
        !'a'.is_whitespace(),
{
    proof {
        reveal_strlit("a"); reveal_strlit("*");
        reveal_strlit("--agent-log-gate-status"); reveal_strlit("--agent-log-gate-replace");
        reveal_strlit("--agent-log-gate-close"); reveal_strlit("--agent-log-legacy-answer-prepare");
    }
    let empty = segment_operator_shape(&[]);
    let legacy = segment_operator_shape(legacy_args);
    assert(empty is Err && (legacy matches Ok(SegmentOperationInput::LegacyAnswer {agent, sequence}) && agent@ == "a"@ && sequence@ == legacy_args@[2]@)); // checks segment_operator_shape_rule with segment_operator_parse_client::check_segment_operator_shape in segment_operator_parse_boundary::operator_shape_preserves_owner_parser_and_original_inputs
}

pub fn check_segment_operator_gate_access() {
    let read = segment_operator_gate_access(true);
    let write = segment_operator_gate_access(false);
    assert(read is GateRead && write is GateWrite); // checks segment_operator_gate_access_rule with segment_operator_parse_client::check_segment_operator_gate_access in segment_operator_parse_boundary::operator_shape_preserves_owner_parser_and_original_inputs
}

pub fn check_segment_operator_access() {
    let role = SegmentOperation::<bool, u8>::Role(SegmentAccess::GateRead);
    let gate = SegmentOperation::<bool, u8>::Gate(false);
    let explicit = segment_operator_access(&role,
        |observed: &bool| -> (result: bool) ensures result == *observed { *observed },
    );
    let update = segment_operator_access(&gate,
        |observed: &bool| -> (result: bool) ensures result == *observed { *observed },
    );
    assert(explicit is GateRead && update is GateWrite); // checks segment_operator_access_rule with segment_operator_parse_client::check_segment_operator_access in segment_operator_parse_boundary::operator_dispatch_invokes_only_the_selected_owner_parser
}

proof fn parsed_gate_has_one_access<'a, Gate, Audit, Observe: FnOnce(&'a Gate) -> bool>(
    operation: &'a SegmentOperation<Gate, Audit>,
    observe: Observe,
    left: SegmentAccess,
    right: SegmentAccess,
)
    requires
        segment_operator_status_observation(operation, observe),
        segment_operator_access_rule(operation, observe, left),
        segment_operator_access_rule(operation, observe, right),
    ensures left == right,
{
}
}
