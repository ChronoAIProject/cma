//! Validate stored directory tombstone lineage and text fields.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TombstoneParentFacts<'a, H> {
    pub owner: &'a str,
    pub revision: u64,
    pub status: &'a str,
    pub home: &'a Option<H>,
}

/// `same_home` compares the two complete Homes.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires forall |left: &'a Option<H>, right: &'a Option<H>| #[trigger] same_home.requires((left, right)),
    ensures tombstone_parent_rule(&expected, &observed, same_home, matches),
))]
pub fn tombstone_parent_matches<'a, H, F: Fn(&'a Option<H>, &'a Option<H>) -> bool>(
    expected: TombstoneParentFacts<'a, H>,
    observed: TombstoneParentFacts<'a, H>,
    same_home: F,
) -> bool {
    same_home(observed.home, expected.home)
        && expected.owner == observed.owner
        && expected.revision == observed.revision
        && expected.status == observed.status
        && observed.status != "retired"
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures tombstone_home_rule(expected, observed, matches)))]
pub fn tombstone_home_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

/// The complete check of one tombstone: an incarnation, no control characters, the exact home
/// and no component that is empty, `.` or `..`.
// Unicode General Category Cc is exactly the C0, DELETE and C1 controls.
// https://www.unicode.org/Public/UCD/latest/ucd/UnicodeData.txt
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tombstone_path_rule(incarnation, path, valid)))]
pub fn tombstone_path_allowed(incarnation: &str, path: &str) -> bool {
    let mut controls = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant tombstone_controls_read(incarnation@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), controls),
        ensures controls == tombstone_has_control(incarnation@, incarnation@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in incarnation.chars() {
        controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    let incarnation_allowed = !incarnation.is_empty() && !controls;

    let home = ['/', 'h', 'o', 'm', 'e', '/', 'c', 'm', 'a', '/'];
    let mut read = 0usize;
    let mut under_home = true;
    let mut controls = false;
    // The component read so far: 0 is empty, 1 is `.`, 2 is `..`, 3 is any other name.
    let mut name = 0u8;
    let mut refused = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant tombstone_path_read(home@, path@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), read, under_home, controls, name, refused),
        ensures tombstone_path_read(home@, path@, Seq::empty(), read, under_home, controls, name, refused),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in path.chars() {
        controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
        if read < 10 {
            under_home &= scalar == home[read];
            read += 1;
        } else if scalar == '/' {
            refused |= name < 3;
            name = 0;
        } else if scalar == '.' && name < 2 {
            name += 1;
        } else {
            name = 3;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn read_name_is_a_component(text: Seq<char>, end: int)
            requires
                10 <= end <= text.len(), text[7] == 'm', text[8] == 'a', text[9] == '/',
                end == text.len() || text[end] == '/', tombstone_name_before(text, end) < 3,
            ensures
                exists |start: int| #[trigger] tombstone_component(text, start, end)
                    && set![""@, "."@, ".."@].contains(text.subrange(start, end)),
        {
            reveal_strlit(""); reveal_strlit("."); reveal_strlit("..");
            let start = end - tombstone_name_before(text, end);
            let name = text.subrange(start, end);
            assert(tombstone_component(text, start, end));
            assert(name =~= ""@ || name =~= "."@ || name =~= ".."@);
        }
        proof fn component_is_a_read_name(text: Seq<char>, start: int, end: int)
            requires
                tombstone_component(text, start, end), set![""@, "."@, ".."@].contains(text.subrange(start, end)),
            ensures
                tombstone_name_before(text, end) < 3,
        {
            reveal_strlit(""); reveal_strlit("."); reveal_strlit("..");
            let name = text.subrange(start, end);
            assert(name.len() == end - start);
            if name.len() >= 1 { assert(name[0] == text[start]); }
            if name.len() == 2 { assert(name[1] == text[start + 1]); }
        }
        let text = path@;
        assert(home@ =~= "/home/cma/"@) by { reveal_strlit("/home/cma/"); }
        if text.len() >= 10 {
            assert(under_home <==> text.take(10) == home@) by {
                if under_home { assert(text.take(10) =~= home@); }
                if text.take(10) == home@ {
                    assert forall |i: int| 0 <= i < 10 implies #[trigger] text[i] == home@[i] by {
                        assert(text.take(10)[i] == home@[i]);
                    }
                }
            }
            if under_home {
                assert(text[7] == home@[7] && text[8] == home@[8] && text[9] == home@[9]);
                assert forall |end: int| 10 <= end < text.len() && #[trigger] text[end] == '/' && tombstone_name_before(text, end) < 3
                    implies exists |start: int| #[trigger] tombstone_component(text, start, end)
                        && set![""@, "."@, ".."@].contains(text.subrange(start, end)) by { read_name_is_a_component(text, end); }
                if name < 3 { read_name_is_a_component(text, text.len() as int); }
                assert forall |start: int, end: int| #[trigger] tombstone_component(text, start, end)
                    && set![""@, "."@, ".."@].contains(text.subrange(start, end))
                    implies tombstone_name_before(text, end) < 3 by { component_is_a_read_name(text, start, end); }
            }
        }
    }
    incarnation_allowed && !controls && under_home && read == 10 && !refused && name == 3
}
