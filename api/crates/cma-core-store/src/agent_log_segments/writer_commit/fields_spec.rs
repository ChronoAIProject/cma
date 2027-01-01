use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn publication_field_base_rule(name: &str, base: usize) -> bool {
    let bytes = name.spec_bytes();
    &&& base <= bytes.len()
    &&& (forall |i: int| 0 <= i < base ==> #[trigger] bytes[i] != b'.')
    &&& (base < bytes.len() ==> bytes[base as int] == b'.')
}

pub open spec fn log_field_prefix(name: Seq<u8>, own: bool) -> bool {
    own == (LOG_FIELD_PREFIX@.len() <= name.len()
        && forall |i: int| 0 <= i < LOG_FIELD_PREFIX@.len() ==> #[trigger] LOG_FIELD_PREFIX@[i] == name[i])
}

pub open spec fn has_part(name: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < name.len() && #[trigger] name[i] == b'.'
}

pub open spec fn publication_reserved_field_rule<T>(name: &str, derived: Option<&T>, reserved: bool) -> bool {
    let bytes = name.spec_bytes();
    reserved == {
        ||| name@ == "_id"@
        ||| name@ == "document_schema_version"@
        ||| bytes.len() > 0 && bytes[0] == b'$'
        ||| log_field_prefix(bytes, true)
        ||| derived is Some && has_part(bytes)
    }
}

#[verifier::prophetic]
pub open spec fn publication_supplied_field_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    supplied: Option<&'a T>, expected: &'a T, equal: F, agrees: bool,
) -> bool {
    match supplied {
        Some(supplied) => equal.ensures((supplied, expected), agrees),
        None => agrees,
    }
}

pub open spec fn optional_text(text: Option<&str>) -> Option<Seq<char>> {
    match text { Some(text) => Some(text@), None => None }
}

pub open spec fn publication_envelope_rule(
    source: SourceFormat, incarnation: &str, head: i64, envelope: LogEnvelope,
) -> bool {
    &&& envelope.version.0@ == "document_schema_version"@
    &&& envelope.format.0@ == "agent_log_format"@
    &&& envelope.incarnation.0@ == "agent_log_incarnation"@
    &&& envelope.head.0@ == "agent_log_head_revision"@
    &&& match source {
        SourceFormat::Legacy => envelope.version.1 == 1 && envelope.format.1 is None
            && envelope.incarnation.1 is None && envelope.head.1 is None,
        SourceFormat::Segmented => envelope.version.1 == 2
            && optional_text(envelope.format.1) == Some("segmented_v1"@)
            && optional_text(envelope.incarnation.1) == Some(incarnation@) && envelope.head.1 == Some(head),
    }
}

pub open spec fn named_position(field: (&str, i64), name: Seq<char>, value: i64) -> bool {
    field.0@ == name && field.1 == value
}

pub open spec fn named_text(field: (&str, &str), name: Seq<char>, value: &str) -> bool {
    field.0@ == name && field.1@ == value@
}

pub open spec fn publication_agent_guard_rule(captured: CapturedAgent, guard: AgentGuard) -> bool {
    &&& named_text(guard.id, "_id"@, captured.id)
    &&& named_position(guard.positions@[0], "revision"@, captured.revision)
    &&& named_position(guard.positions@[1], "record.revision"@, captured.revision)
    &&& named_position(guard.positions@[2], "last_seq"@, captured.last)
    &&& named_position(guard.positions@[3], "record.conversation.last_seq"@, captured.last)
    &&& guard.generation.0@ == "record.conversation.runtime_generation"@
    &&& guard.generation.1 == captured.generation
    &&& guard.conversation.0@ == "record.conversation.conversation_id"@
    &&& optional_text(guard.conversation.1) == optional_text(captured.conversation)
    &&& named_text(guard.names@[0], "status"@, captured.status)
    &&& named_text(guard.names@[1], "creation_key"@, captured.creation@[0])
    &&& named_text(guard.names@[2], "creation_fingerprint"@, captured.creation@[1])
    &&& named_text(guard.names@[3], "record.created_at"@, captured.creation@[2])
    &&& named_text(guard.names@[4], "owner"@, captured.owner)
    &&& named_text(guard.names@[5], "sandbox_id"@, captured.sandbox)
    &&& named_text(guard.names@[6], "workspace_id"@, captured.workspace)
    &&& guard.absent@[0]@ == "channel_history_seal"@
    &&& guard.absent@[1]@ == "channel_reuse_cleanup_execution"@
    &&& guard.absent@[2]@ == "agent_log_integrity_quarantine_v1"@
}

pub open spec fn agent_log_write_failure_rule(unresolved: bool, duplicate: bool, failure: WriteFailure) -> bool {
    (failure is Conflict) == (duplicate && !unresolved)
}

pub open spec fn publication_queued_write_rule<P>(permit: Option<&P>, queued: bool) -> bool {
    queued == (permit is None)
}

pub open spec fn publication_field_term_rule<T>(place: FieldPlace, planned: Option<T>, term: FieldTerm<T>) -> bool {
    &&& (planned matches Some(value) ==> term == FieldTerm::Value(value))
    &&& (planned is None && place is NextRow ==> term is Omitted)
    &&& (planned is None && place is Guard ==> term is MustBeAbsent)
}

}
