verus! {

pub open spec fn continuation_key_rule<Proof>(
    provenance: &ExternalEventContinuation<Proof>, result: (&str, &str),
) -> bool {
    result.0@ == provenance.parent_command_id.0@ && result.1@ == provenance.artifact_id@
}

}
