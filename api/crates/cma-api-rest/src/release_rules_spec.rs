use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn inspected_share_text(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed
    &&& rest =~= text.skip(consumed)
    &&& forall|i: int| 0 <= i < consumed ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn nonblank_share(value: &str) -> bool {
    &&& value.spec_bytes().len() <= 128
    &&& (exists|i: int| 0 <= i < value@.len() && !(#[trigger] value@[i]).is_whitespace())
}

pub open spec fn share_identifier_rule(value: &str, result: bool) -> bool {
    result <==> nonblank_share(value)
}

pub open spec fn revocation_admission_rule<S>(
    service: Option<S>, share: &str, revision: u64, result: Result<S, RevocationAdmissionError>,
) -> bool {
    let valid = nonblank_share(share) && 0 < revision < 9223372036854775808;
    &&& (result == Err(RevocationAdmissionError::Invalid) <==> !valid)
    &&& (result == Err(RevocationAdmissionError::Unavailable) <==> valid && service.is_none())
    &&& (result is Ok <==> valid && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == service.unwrap())
}

pub open spec fn revocation_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn revocation_link_rule(operation: Seq<u8>, result: bool) -> bool {
    result <==> operation.len() == 64
        && forall|i: int| 0 <= i < operation.len() ==> revocation_hex_byte(#[trigger] operation[i])
}

pub open spec fn export_admission_rule<A, Q, E>(
    authority: Option<A>, query: Result<Q, E>, result: Result<(A, Q), ExportAdmissionError>,
) -> bool {
    &&& (result == Err(ExportAdmissionError::OwnerSessionRequired) <==> authority.is_none())
    &&& (result == Err(ExportAdmissionError::InvalidQuery) <==> authority.is_some() && query is Err)
    &&& (result is Ok <==> authority.is_some() && query is Ok)
    &&& (result is Ok ==> result->Ok_0 == (authority.unwrap(), query->Ok_0))
}

pub open spec fn export_cursor_rule(cursor: Option<&[u8]>, result: bool) -> bool {
    result <==> cursor.is_none() || crate::request_rules::embed_identifier_rule(cursor.unwrap()@, true)
}

pub open spec fn export_window_rule(
    turn: Option<u64>, after: Option<u64>, through: Option<u64>, result: Option<(u64, u64, u64)>,
) -> bool {
    &&& (result.is_some() <==> turn.is_some() && after.is_some() && through.is_some())
    &&& (result.is_some() ==> result.unwrap() == (turn.unwrap(), after.unwrap(), through.unwrap()))
}

pub open spec fn export_append_rule(written: usize, new: usize, result: bool) -> bool {
    result <==> written as int + new as int <= 1048576
}

pub open spec fn revocation_parts_rule<B, K, BE, KE>(
    body: Result<B, BE>, key: Result<K, KE>, result: Result<(B, K), RevocationPartsError<BE, KE>>,
) -> bool {
    &&& (body is Err ==> result == Err(RevocationPartsError::Body(body->Err_0)))
    &&& (body is Ok && key is Err ==> result == Err(RevocationPartsError::Key(key->Err_0)))
    &&& (result is Ok <==> body is Ok && key is Ok)
    &&& (result is Ok ==> result->Ok_0 == (body->Ok_0, key->Ok_0))
}

pub open spec fn share_action_rule<S, M>(share: S, mode: Option<M>, result: ShareAction<S, M>) -> bool {
    &&& (mode.is_none() <==> result == ShareAction::Revoke(share))
    &&& (mode.is_some() ==> result == ShareAction::SetMode(share, mode.unwrap()))
}

pub open spec fn transcript_request_rule(
    agent: &str, cursor_agent: Option<&str>, turn: Option<u64>, after: Option<u64>,
    through: Option<u64>, limit: Option<u16>, result: Option<ExportTranscriptWindow>,
) -> bool {
    let initial = turn.is_none() && after.is_none() && through.is_none() && cursor_agent.is_none();
    let continuation = turn.is_some() && after.is_some() && through.is_some() && limit.is_some()
        && cursor_agent.is_some() && cursor_agent.unwrap()@ == agent@;
    let valid = crate::request_rules::embed_identifier_rule(agent.spec_bytes(), true)
        && (initial || continuation);
    &&& (result.is_some() <==> valid)
    &&& (valid ==> result.unwrap().turn == turn && result.unwrap().after == after
        && result.unwrap().through == through
        && result.unwrap().limit == if limit.is_some() { limit.unwrap() } else { 32 })
}

}
