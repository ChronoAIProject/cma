verus! {

pub open spec fn response_metadata_rule<C, M, P>(
    envelope: &AgentCommandEnvelope<C, M, P>, result: ResponseMetadata<'_, M>,
) -> bool {
    match (envelope.continuation, result) {
        (Some(record), ResponseMetadata::Continuation(fields)) => {
            &&& fields@[0].0@ == "cma_parent_command_id"@ && fields@[0].1@ == record.parent_command_id.0@
            &&& fields@[1].0@ == "cma_parent_response_id"@ && fields@[1].1@ == record.parent_response_id.0@
            &&& fields@[2].0@ == "cma_parent_fingerprint"@ && fields@[2].1@ == record.parent_fingerprint@
            &&& fields@[3].0@ == "cma_artifact_id"@ && fields@[3].1@ == record.artifact_id@
            &&& fields@[4].0@ == "cma_command_fingerprint"@ && fields@[4].1@ == envelope.request_fingerprint@
        }
        (None, ResponseMetadata::Message(carried)) =>
            envelope.command matches AgentCommand::Message { metadata, .. } && *carried == metadata,
        (None, ResponseMetadata::Empty) => !(envelope.command is Message),
        _ => false,
    }
}

}
