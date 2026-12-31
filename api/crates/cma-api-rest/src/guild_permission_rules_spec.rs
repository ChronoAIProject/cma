verus! {

pub open spec fn guild_management_path_rule(path: Seq<u8>, result: bool) -> bool {
    let root = b"/api/v1/guild-shares"@;
    let boundary = root.len() as int;
    result <==> boundary <= path.len()
        && path.take(boundary) == root
        && (path.len() == boundary || path[boundary] == b'/')
}

pub open spec fn guild_mutation_reply_rule<T, E>(
    outcome: Result<(T, bool), E>,
    result: GuildMutationReply<T, E>,
) -> bool {
    &&& (result is Refused <==> outcome.is_err())
    &&& (result is Created <==> outcome.is_ok() && outcome->Ok_0.1)
    &&& (result is Retained <==> outcome.is_ok() && !outcome->Ok_0.1)
    &&& (if let GuildMutationReply::Created(record) = result {
        outcome == Ok((record, true))
    } else {
        true
    })
    &&& (if let GuildMutationReply::Retained(record) = result {
        outcome == Ok((record, false))
    } else {
        true
    })
    &&& (if let GuildMutationReply::Refused(error) = result {
        outcome == Err(error)
    } else {
        true
    })
}

pub open spec fn guild_next_cursor_index_rule(
    row_count: usize,
    limit: usize,
    result: Option<usize>,
) -> bool {
    let has_cursor = row_count == limit && row_count != 0;
    match result {
        Some(index) => has_cursor && index as int + 1 == row_count as int,
        None => !has_cursor,
    }
}

pub open spec fn guild_launch_input_rule<K, B, KE, BE>(
    key: Result<K, KE>,
    body: Result<B, BE>,
    result: Result<(K, B), GuildLaunchInputRefusal<KE, BE>>,
) -> bool {
    &&& (result.is_ok() <==> key.is_ok() && body.is_ok())
    &&& (result.is_ok() ==> result == Ok((key->Ok_0, body->Ok_0)))
    &&& (key.is_err() ==> result == Err(GuildLaunchInputRefusal::Key(key->Err_0)))
    &&& (key.is_ok() && body.is_err() ==> result == Err(GuildLaunchInputRefusal::Body(body->Err_0)))
}

pub open spec fn guild_share_status_rule(refusal: GuildShareRefusal, status: u16) -> bool {
    &&& (status == 403 <==> refusal is Forbidden || refusal is AccountDeletionInProgress)
    &&& (status == 404 <==> refusal is NotFound)
    &&& (status == 400 <==> refusal is Invalid)
    &&& (status == 409 <==> refusal is VersionConflict || refusal is StateConflict
        || refusal is Closed || refusal is AgentSuperseded || refusal is AgentAlreadyShared
        || refusal is SuccessorInLineage || refusal is LineageFull || refusal is HandoverPending)
    &&& (status == 503 <==> refusal is Disabled || refusal is Unavailable)
}

pub open spec fn guild_launch_status_rule<E>(
    refusal: GuildLaunchRefusal<E>, result: Result<u16, E>,
) -> bool {
    &&& (result.is_err() <==> refusal is Share)
    &&& (if let GuildLaunchRefusal::Share(error) = refusal { result == Err(error) } else { true })
    &&& (result == Ok(422u16) <==> refusal is Invalid)
    &&& (result == Ok(404u16) <==> refusal is GrantNotFound)
    &&& (result == Ok(409u16) <==> refusal is GrantActive)
    &&& (result == Ok(503u16) <==> refusal is Disabled || refusal is LimitsUnconfigured)
}

}
