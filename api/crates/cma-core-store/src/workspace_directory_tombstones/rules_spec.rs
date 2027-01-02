verus! {

/// The two complete Homes are always compared first, with one answer.
#[verifier::prophetic]
pub open spec fn parent_home_answers<'a, H, F: Fn(&'a Option<H>, &'a Option<H>) -> bool>(
    expected: &TombstoneParentFacts<'a, H>, observed: &TombstoneParentFacts<'a, H>, same_home: F,
) -> bool {
    crate::rules::answers_one_result_for(same_home, observed.home, expected.home)
}

#[verifier::prophetic]
pub open spec fn tombstone_parent_rule<'a, H, F: Fn(&'a Option<H>, &'a Option<H>) -> bool>(
    expected: &TombstoneParentFacts<'a, H>, observed: &TombstoneParentFacts<'a, H>, same_home: F, matches: bool,
) -> bool {
    let same_row = (expected.owner@, expected.revision, expected.status@)
        == (observed.owner@, observed.revision, observed.status@);
    (same_home.ensures((observed.home, expected.home), false) && !matches)
        || (same_home.ensures((observed.home, expected.home), true)
            && (matches <==> same_row && observed.status@ != "retired"@))
}

pub open spec fn tombstone_home_rule(expected: &str, observed: &str, matches: bool) -> bool {
    matches <==> observed@ == expected@
}

pub open spec fn tombstone_control(scalar: char) -> bool {
    scalar <= '\u{1f}' || '\u{7f}' <= scalar <= '\u{9f}'
}

pub open spec fn tombstone_has_control(text: Seq<char>, end: int) -> bool {
    exists |i: int| 0 <= i < end && tombstone_control(#[trigger] text[i])
}

/// One name below the home, from the slash before it to the next slash or the end.
pub open spec fn tombstone_component(text: Seq<char>, start: int, end: int) -> bool {
    &&& 10 <= start <= end <= text.len()
    &&& text[start - 1] == '/'
    &&& (end == text.len() || text[end] == '/')
    &&& forall |i: int| start <= i < end ==> #[trigger] text[i] != '/'
}

pub open spec fn tombstone_path_rule(incarnation: &str, path: &str, valid: bool) -> bool {
    valid <==> {
        &&& incarnation@.len() > 0
        &&& !tombstone_has_control(incarnation@, incarnation@.len() as int)
        &&& !tombstone_has_control(path@, path@.len() as int)
        &&& path@.len() >= 10 && path@.take(10) == "/home/cma/"@
        &&& forall |start: int, end: int| #[trigger] tombstone_component(path@, start, end) ==>
            !set![""@, "."@, ".."@].contains(path@.subrange(start, end))
    }
}

pub open spec fn tombstone_controls_read(text: Seq<char>, rest: Seq<char>, controls: bool) -> bool {
    let read = text.len() - rest.len();
    &&& 0 <= read <= text.len()
    &&& rest =~= text.skip(read)
    &&& controls == tombstone_has_control(text, read)
}

/// The name that ends before `end`: 0 is empty, 1 is `.`, 2 is `..`, 3 is any other.
pub open spec fn tombstone_name_before(text: Seq<char>, end: int) -> int {
    if text[end - 1] == '/' {
        0
    } else if text[end - 1] == '.' && text[end - 2] == '/' {
        1
    } else if text[end - 1] == '.' && text[end - 2] == '.' && text[end - 3] == '/' {
        2
    } else {
        3
    }
}

pub open spec fn tombstone_path_read(
    home: Seq<char>, text: Seq<char>, rest: Seq<char>, read: usize, under_home: bool, controls: bool, name: u8, refused: bool,
) -> bool {
    let done = text.len() - rest.len();
    &&& home == seq!['/', 'h', 'o', 'm', 'e', '/', 'c', 'm', 'a', '/']
    &&& tombstone_controls_read(text, rest, controls)
    &&& read == (if done < 10 { done } else { 10 })
    &&& under_home == (forall |i: int| 0 <= i < read ==> #[trigger] text[i] == home[i])
    &&& done < 10 ==> name == 0 && !refused
    &&& done >= 10 && under_home ==> {
        &&& name == tombstone_name_before(text, done)
        &&& refused == (exists |end: int| 10 <= end < done && #[trigger] text[end] == '/' && tombstone_name_before(text, end) < 3)
    }
}


pub open spec fn tombstone_clear_plan_rule<'a>(
    home: &str, confirmed: &'a [(&'a str, &'a str, &'a str)],
    plan: TombstoneClear<'a, (&'a str, &'a str, &'a str)>,
) -> bool {
    let foreign = exists|i: int| 0 <= i < confirmed.len() && (#[trigger] confirmed[i]).0@ != home@;
    match plan {
        TombstoneClear::Empty => confirmed.len() == 0,
        TombstoneClear::Conflict => foreign,
        TombstoneClear::Pull(rows) => confirmed.len() > 0 && !foreign && rows@ == confirmed@,
    }
}

pub open spec fn pending_tombstones_prefix<T>(rows: Seq<Option<T>>, end: int) -> Seq<T>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else {
        let prior = pending_tombstones_prefix(rows, end - 1);
        match rows[end - 1] {
            Some(row) => prior.push(row),
            None => prior,
        }
    }
}

pub open spec fn select_pending_tombstones_rule<T>(rows: Seq<Option<T>>, selected: Seq<T>) -> bool {
    selected == pending_tombstones_prefix(rows, rows.len() as int)
}

pub open spec fn tombstone_input_rule<'a, T>(
    input: Option<Option<&'a [T]>>, result: TombstoneInput<'a, T>,
) -> bool {
    match input {
        None => result is Missing,
        Some(None) => result is WrongShape,
        Some(Some(rows)) => result matches TombstoneInput::Decode(original) && original == rows,
    }
}
}
