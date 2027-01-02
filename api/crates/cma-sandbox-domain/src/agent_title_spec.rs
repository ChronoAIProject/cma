use vstd::std_specs::iter::IteratorSpec;
use self::edges::{
    markdown_end_text, markdown_start_text, title_decoration, title_trim, wrapper_text,
};

verus! {

pub open spec fn title_control(c: char) -> bool {
    (c as u32) < 32 || 127 <= (c as u32) < 160
}

pub open spec fn title_has_control(value: Seq<char>) -> bool {
    exists |i: int| 0 <= i < value.len() && title_control(#[trigger] value[i])
}

spec fn title_admission_result(value: Seq<char>, answer: TitleAdmission) -> bool {
    &&& (answer is Empty) <==> value.len() == 0
    &&& (answer is TooLong) <==> value.len() > AGENT_TITLE_SCALARS
    &&& (answer is ContainsControl) <==> (0 < value.len() <= AGENT_TITLE_SCALARS
        && title_has_control(value))
    &&& (answer is CheckCanonical) <==> (0 < value.len() <= AGENT_TITLE_SCALARS
        && !title_has_control(value))
}

spec fn title_canonical_result(value: Seq<char>, cleaned: Option<String>, equal: bool) -> bool {
    equal <==> (cleaned matches Some(cleaned) && cleaned@ == value)
}

pub open spec fn first_title_line(text: Seq<char>) -> Seq<char>
    decreases text.len(),
{
    if text.len() == 0 || text.first() == '\r' || text.first() == '\n' {
        Seq::empty()
    } else if title_control(text.first()) {
        first_title_line(text.drop_first())
    } else {
        seq![text.first()] + first_title_line(text.drop_first())
    }
}

pub open spec fn ornament(c: char) -> bool {
    c.is_whitespace() || title_decoration(c)
        || c == '#' || c == '*' || c == '_' || c == '~' || c == '=' || c == '|'
        || c == '>' || c == '`' || c == '"' || c == '\''
}

pub open spec fn title_has_content(text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < text.len() && !ornament(#[trigger] text[i])
}

pub open spec fn title_cleanup_pass(text: Seq<char>) -> Seq<char> {
    title_trim(title_trim(title_trim(wrapper_text(markdown_end_text(markdown_start_text(text))),
        false), true), false)
}

pub open spec fn title_stable(text: Seq<char>) -> Seq<char>
    decreases text.len(),
{
    let next = title_cleanup_pass(text);
    if next.len() < text.len() { title_stable(next) } else { text }
}

pub open spec fn sanitized_title_text(value: Seq<char>, limit: usize) -> Option<Seq<char>> {
    let stable = title_stable(title_trim(first_title_line(value), false));
    let count = if limit < stable.len() { limit as int } else { stable.len() as int };
    let bounded = title_trim(title_trim(title_trim(stable.take(count), false), true), false);
    if title_has_content(stable) && title_has_content(bounded) { Some(bounded) } else { None }
}

pub open spec fn sanitized_title_result(value: Seq<char>, limit: usize, answer: Option<String>) -> bool {
    match answer {
        Some(answer) => sanitized_title_text(value, limit) == Some(answer@),
        None => sanitized_title_text(value, limit) is None,
    }
}

pub open spec fn agent_title_rejection(value: Seq<char>) -> Option<TitleRejection> {
    if value.len() == 0 {
        Some(TitleRejection::Empty)
    } else if value.len() > AGENT_TITLE_SCALARS {
        Some(TitleRejection::TooLong)
    } else if title_has_control(value) {
        Some(TitleRejection::ContainsControl)
    } else if sanitized_title_text(value, AGENT_TITLE_SCALARS) != Some(value) {
        Some(TitleRejection::NotSanitized)
    } else {
        None
    }
}

pub open spec fn validate_agent_title_result(value: Seq<char>, answer: Result<(), TitleRejection>) -> bool {
    match answer {
        Ok(()) => agent_title_rejection(value) is None,
        Err(reason) => agent_title_rejection(value) == Some(reason),
    }
}

pub open spec fn sanitize_agent_title_result(value: Seq<char>, answer: Option<String>) -> bool {
    let expected = match sanitized_title_text(value, AGENT_TITLE_SCALARS) {
        Some(cleaned) if agent_title_rejection(cleaned) is None => Some(cleaned),
        _ => None,
    };
    match answer {
        None => expected is None,
        Some(cleaned) => expected == Some(cleaned@),
    }
}

}
