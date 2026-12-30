verus! {

pub open spec fn media_continuation_kind_tag(kind: MediaContinuationKind) -> Seq<char> {
    match kind {
        MediaContinuationKind::Original => "original"@,
        MediaContinuationKind::Transcript => "transcript"@,
        MediaContinuationKind::TextExcerpt => "text_excerpt"@,
    }
}

pub open spec fn media_continuation_kind_tag_rule(kind: MediaContinuationKind, result: &str) -> bool {
    result@ == media_continuation_kind_tag(kind)
}

} // verus!
