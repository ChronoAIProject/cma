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

} // verus!
