use cma_conversation_service::media_continuations::MediaUploadIntent;
use vstd::prelude::*;

verus! {

pub fn check_upload_intent(stored: &MediaUploadIntent, incoming: &MediaUploadIntent) {
    let same = stored.matches(incoming);
    assert(same ==> stored.agent_id@ == incoming.agent_id@ && stored.parent_fingerprint@ == incoming.parent_fingerprint@);
    assert(same ==> stored.binding_generation == incoming.binding_generation && stored.source_generation == incoming.source_generation);
    assert(stored.content_sha256@ != incoming.content_sha256@ || stored.source_sha256@ != incoming.source_sha256@ ==> !same);
}

pub fn exact_upload_replay_requires_same_expiry(retained: &MediaUploadIntent, proposed: &MediaUploadIntent) {
    let same_intent = retained.matches(proposed);
    let stored = MediaUploadIntent {
        id: &"att_original".to_string(),
        parent_command_id: &"cmd_original".to_string(),
        parent_fingerprint: &"parent".to_string(),
        agent_id: &"agt_original".to_string(),
        binding_generation: 5,
        source_generation: Some(7),
        source_expires_at: 2_000_000_000,
        attachment_index: 2,
        kind: 0,
        name: &"clip.wav".to_string(),
        media_type: &"audio/wav".to_string(),
        size_bytes: 4096,
        content_sha256: &"source".to_string(),
        source_sha256: &"source".to_string(),
        text_sha256: &None,
    };
    let incoming = MediaUploadIntent { source_expires_at: 2_000_000_001, ..stored };
    let same = stored.matches(&stored);
    let changed = stored.matches(&incoming);
    assert((retained.source_expires_at != proposed.source_expires_at ==> !same_intent) && same && !changed); // checks media_upload_intent_rule with exact_upload_replay_requires_same_expiry in media_upload_replay_requires_every_intent_field
}

} // verus!
