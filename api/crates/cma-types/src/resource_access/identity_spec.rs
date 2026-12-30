verus! {
// Attribution never grants authority. Padding is allowed on the subject,
// but not on an API delegation, which must also be free of Unicode controls.
pub open spec fn ordinary_result(kind: ActorKind, subject: usize,
                                 delegation: Option<Delegation>, answer: bool) -> bool {
    answer == (subject > 0 && (kind == ActorKind::Human || (kind == ActorKind::Api
        && match delegation {
            None => true,
            Some(d) => 1 <= d.bytes <= 256 && d.trimmed == d.bytes && !d.controls,
        })))
}
}
