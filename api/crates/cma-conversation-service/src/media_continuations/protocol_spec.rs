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

pub open spec fn media_continuation_kind_ordinal(kind: MediaContinuationKind) -> u32 {
    match kind {
        MediaContinuationKind::Original => 0,
        MediaContinuationKind::Transcript => 1,
        MediaContinuationKind::TextExcerpt => 2,
    }
}

pub open spec fn media_continuation_kind_wire_rule(
    kind: MediaContinuationKind,
    form: (u32, &str),
) -> bool {
    form.0 == media_continuation_kind_ordinal(kind)
        && media_continuation_kind_tag_rule(kind, form.1)
}

pub open spec fn media_continuation_kind_from_ordinal_rule(
    ordinal: u32,
    kind: Option<MediaContinuationKind>,
) -> bool {
    match kind {
        Some(kind) => media_continuation_kind_ordinal(kind) == ordinal,
        None => ordinal >= 3,
    }
}

} // verus!
