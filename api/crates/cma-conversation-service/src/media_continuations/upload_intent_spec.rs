verus! {

pub open spec fn media_upload_intent_rule(
    stored: &MediaUploadIntent, incoming: &MediaUploadIntent, result: bool,
) -> bool {
    let stored_parent = (stored.parent_command_id@, stored.parent_fingerprint@, stored.agent_id@);
    let incoming_parent = (incoming.parent_command_id@, incoming.parent_fingerprint@, incoming.agent_id@);
    let stored_authority = (stored.binding_generation, stored.source_generation);
    let incoming_authority = (incoming.binding_generation, incoming.source_generation);
    let stored_artifact = (stored.attachment_index, stored.kind@, stored.name@, stored.media_type@, stored.size_bytes);
    let incoming_artifact = (incoming.attachment_index, incoming.kind@, incoming.name@, incoming.media_type@, incoming.size_bytes);
    let stored_text = match stored.text_sha256 { Some(text) => Some(text@), None => None };
    let incoming_text = match incoming.text_sha256 { Some(text) => Some(text@), None => None };
    let stored_digests = (stored.content_sha256@, stored.source_sha256@, stored_text);
    let incoming_digests = (incoming.content_sha256@, incoming.source_sha256@, incoming_text);
    let same_source = stored.source_expires_at == incoming.source_expires_at;
    let same_record = stored.id@ == incoming.id@
        && stored_parent == incoming_parent
        && stored_authority == incoming_authority
        && stored_artifact == incoming_artifact
        && stored_digests == incoming_digests;
    &&& result ==> same_record
    &&& same_record && same_source ==> result
    &&& !same_source ==> !result
}

} // verus!
