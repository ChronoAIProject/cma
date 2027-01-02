verus! {
pub open spec fn segment_operator_role_rule(name: Seq<char>, result: Result<SegmentAccess, &str>) -> bool {
    match result {
        Ok(SegmentAccess::Audit) => name == "audit"@,
        Ok(SegmentAccess::ActiveProof) => name == "active-proof"@,
        Ok(SegmentAccess::LegacyAnswer) => name == "legacy-answer"@,
        Ok(SegmentAccess::GateRead) => name == "gate-read"@,
        Ok(SegmentAccess::GateWrite) => name == "gate-write"@,
        Err(error) => name != "audit"@ && name != "active-proof"@ && name != "legacy-answer"@
            && name != "gate-read"@ && name != "gate-write"@ && error@ == "unknown operator role"@,
    }
}

pub open spec fn segment_forbidden_database_character(character: char) -> bool {
    character.is_whitespace() || character == '/' || character == '\\' || character == '.'
        || character == '"' || character == '$' || character == '\0'
}

pub open spec fn segment_operator_database_rule(name: &str, result: Result<(), &str>) -> bool {
    let bytes = vstd::utf8::encode_utf8(name@);
    let allowed = 1 <= bytes.len() <= 63 && (forall |i:int| 0 <= i < name@.len()
        ==> !segment_forbidden_database_character(#[trigger] name@[i]));
    match result {
        Ok(_) => allowed,
        Err(error) => !allowed && error@ == "invalid database name"@,
    }
}

pub open spec fn segment_forbidden_agent_character(character: char) -> bool {
    character.is_whitespace() || character <= '\u{1f}' || '\u{7f}' <= character <= '\u{9f}'
}

pub open spec fn segment_operator_agent_rule(agent: Seq<char>, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(agent);
    result == (1 <= bytes.len() <= 512 && bytes[0] != b'-' && agent != "*"@
        && (forall |i:int| 0 <= i < agent.len() ==> !segment_forbidden_agent_character(#[trigger] agent[i])))
}

pub open spec fn segment_operator_legacy_sequence_rule(observed: Option<i64>, result: Result<u64, &str>) -> bool {
    match observed {
        Some(sequence) if sequence >= 2 => result == Ok(sequence as u64),
        _ => result matches Err(error) && error@ == "invalid legacy answer sequence"@,
    }
}

pub open spec fn segment_operator_cli_selected_rule(first: Option<&str>, result: bool) -> bool {
    result == (first matches Some(flag)
        && (seq![b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-'].is_prefix_of(vstd::utf8::encode_utf8(flag@))
        || flag@ == "--print-agent-log-operator-role"@))
}

pub open spec fn segment_operator_shape_rule(args: Seq<String>, result: Result<SegmentOperationInput<'_>, &str>) -> bool {
    let head = args.first()@;
    let gate = args.len() > 0 && seq![
        "--agent-log-gate-status"@, "--agent-log-gate-replace"@, "--agent-log-gate-close"@
    ].contains(head);
    let audit_prefix = seq![b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-', b'a', b'u', b'd', b'i', b't', b'-'];
    let audit = args.len() > 0 && audit_prefix.is_prefix_of(vstd::utf8::encode_utf8(head));
    let active = args.len() == 2 && head == "--agent-log-active-proof-prepare"@
        && segment_operator_agent_rule(args[1]@, true);
    let legacy = args.len() == 3 && head == "--agent-log-legacy-answer-prepare"@
        && segment_operator_agent_rule(args[1]@, true);
    let role = args.len() == 2 && head == "--print-agent-log-operator-role"@;
    match result {
        Ok(SegmentOperationInput::Gate) => gate,
        Ok(SegmentOperationInput::Audit) => audit,
        Ok(SegmentOperationInput::ActiveProof(agent)) => active && agent@ == args[1]@,
        Ok(SegmentOperationInput::LegacyAnswer { agent, sequence }) => legacy
            && agent@ == args[1]@ && sequence@ == args[2]@,
        Ok(SegmentOperationInput::Role(access)) => role && segment_operator_role_rule(args[1]@, Ok(access)),
        Err(error) => if role {
            segment_operator_role_rule(args[1]@, Err(error))
        } else {
            !(gate || audit || active || legacy) && error@ == "unsupported Agent log operator arguments"@
        },
    }
}

pub open spec fn segment_operator_gate_access_rule(status: bool, result: SegmentAccess) -> bool {
    (result is GateRead && status) || (result is GateWrite && !status)
}

#[verifier::prophetic]
pub open spec fn segment_operator_status_observation<'a, Gate, Audit, Observe: FnOnce(&'a Gate) -> bool>(
    operation: &'a SegmentOperation<Gate, Audit>, observe_status: Observe,
) -> bool {
    match operation {
        SegmentOperation::Gate(command) => observe_status.requires((command,))
            && (forall |first: bool, second: bool|
                #[trigger] observe_status.ensures((command,), first)
                    && #[trigger] observe_status.ensures((command,), second) ==> first == second),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn segment_operator_access_rule<'a, Gate, Audit, Observe: FnOnce(&'a Gate) -> bool>(
    operation: &'a SegmentOperation<Gate, Audit>, observe_status: Observe, result: SegmentAccess,
) -> bool {
    match operation {
        SegmentOperation::Gate(command) => exists |status: bool|
            observe_status.ensures((command,), status) && segment_operator_gate_access_rule(status, result),
        SegmentOperation::Role(access) => result == *access,
        SegmentOperation::Audit { .. } => result is Audit,
        SegmentOperation::ActiveProof(_) => result is ActiveProof,
        SegmentOperation::LegacyAnswer { .. } => result is LegacyAnswer,
    }
}
}
