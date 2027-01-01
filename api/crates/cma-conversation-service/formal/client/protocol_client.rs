use cma_conversation_service::media_continuations::protocol::{
    media_continuation_kind_from_ordinal, media_continuation_kind_wire,
};

verus! {

pub fn continuation_kind_has_the_exact_wire_tag() {
    let original = MediaContinuationKind::Original.as_str();
    let transcript = MediaContinuationKind::Transcript.as_str();
    let excerpt = MediaContinuationKind::TextExcerpt.as_str();
    proof {
        reveal_strlit("original");
        reveal_strlit("transcript");
        reveal_strlit("text_excerpt");
    }
    assert(original@ == "original"@ && transcript@ == "transcript"@ && excerpt@ == "text_excerpt"@); // checks media_continuation_kind_tag_rule with continuation_kind_has_the_exact_wire_tag in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn media_continuation_wire_orders_every_variant() {
    let original = media_continuation_kind_wire(MediaContinuationKind::Original);
    let transcript = media_continuation_kind_wire(MediaContinuationKind::Transcript);
    let excerpt = media_continuation_kind_wire(MediaContinuationKind::TextExcerpt);
    assert(original.0 == 0 && transcript.0 == 1 && excerpt.0 == 2 && excerpt.1@ == "text_excerpt"@); // checks media_continuation_kind_wire_rule with media_continuation_wire_orders_every_variant in media_continuation_kind_keeps_old_ordinals_and_tags
}

pub fn media_continuation_ordinal_matches_the_stored_kind() {
    let original = media_continuation_kind_from_ordinal(0);
    let transcript = media_continuation_kind_from_ordinal(1);
    let excerpt = media_continuation_kind_from_ordinal(2);
    let unknown = media_continuation_kind_from_ordinal(3);
    let ghost exact = original == Some(MediaContinuationKind::Original)
        && transcript == Some(MediaContinuationKind::Transcript)
        && excerpt == Some(MediaContinuationKind::TextExcerpt) && unknown is None;
    assert(exact); // checks media_continuation_kind_from_ordinal_rule with media_continuation_ordinal_matches_the_stored_kind in media_continuation_kind_keeps_old_ordinals_and_tags
}

} // verus!
