verus! {

pub open spec fn title_history_span_rule(span: TitleSpan, same_first: bool, result: bool) -> bool {
    result == (span.through > span.after && span.current - span.claimed == span.through - span.after && same_first)
}

pub open spec fn title_history_pin_rule(unresolved: bool, pinned: bool, result: bool) -> bool {
    result == (unresolved && pinned)
}

pub open spec fn title_history_entry_rule(before: bool, span: TitleSpan, now: TitledAgent<'_>, owner: &str, entry: LoggedTitle<'_>, result: bool) -> bool {
    result == (before && (entry.seq <= span.after || {
        &&& entry.agent@ == now.agent@
        &&& entry.title matches Some((title, source)) && source@ == owner@
            && (entry.seq < span.through || (now.title matches Some(shown) && shown@ == title@ && now.updated_at@ == entry.appended_at@))
    }))
}

pub open spec fn title_history_page_rule(cursor: u64, through: u64, size: u16, next: Option<u64>) -> bool {
    next == if cursor + size < through { Some((cursor + size) as u64) } else { None }
}

} // verus!
