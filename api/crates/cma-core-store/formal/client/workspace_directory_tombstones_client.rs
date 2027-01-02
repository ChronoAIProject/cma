use cma_core_store::workspace_directory_tombstones::rules::*;
use vstd::prelude::*;

verus! {
    pub struct Home { volume: u64, released: bool }

    fn same_home(left: &Option<Home>, right: &Option<Home>) -> (same: bool)
        ensures same == (*left == *right),
    {
        match (left, right) {
            (None, None) => true,
            (Some(left), Some(right)) => left.volume == right.volume && left.released == right.released,
            _ => false,
        }
    }

    pub fn parent_keeps_its_revision_status_and_whole_home() {
        let home = Some(Home { volume: 1, released: false });
        let foreign = Some(Home { volume: 2, released: false });
        let released = Some(Home { volume: 1, released: true });
        let missing = None;
        let exact = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home }, same_home);
        let stale = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 6, status: "active", home: &home }, same_home);
        let retired = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "retired", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "retired", home: &home }, same_home);
        let other_home = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &foreign }, same_home);
        let released_home = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &released }, same_home);
        let lost_home = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &home },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active", home: &missing }, same_home);
        assert(exact && !stale && !retired && !other_home && !released_home && !lost_home); // checks tombstone_parent_rule as directory-tombstone-parent with workspace_directory_tombstones_client::parent_keeps_its_revision_status_and_whole_home in workspace_directory_tombstones::tombstone_parent_keeps_its_whole_home
    }

    pub fn home_identity_is_exact(expected: &str, observed: &str) {
        let exact = tombstone_home_matches(expected, observed);
        let same = tombstone_home_matches("retained-home", "retained-home");
        let foreign = tombstone_home_matches("retained-home", "other-home");
        assert((exact <==> observed@ == expected@) && same && !foreign); // checks tombstone_home_rule as directory-tombstone-home with workspace_directory_tombstones_client::home_identity_is_exact in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }

    pub fn a_tombstone_names_one_incarnation_and_one_path_under_the_home(incarnation: &str, path: &str) {
        proof {
            reveal_strlit("/home/cma/"); reveal_strlit(""); reveal_strlit("."); reveal_strlit(".."); reveal_strlit("run");
            reveal_strlit("/home/cma/.p/t"); reveal_strlit("/home/cmb/.p/t"); reveal_strlit("/home/cma/p/../t"); reveal_strlit("/home/cma/./t");
            reveal_strlit("/home/cma/p//t"); reveal_strlit("/home/cma/p\n"); reveal_strlit("r\u{9f}n");
        }
        let any = tombstone_path_allowed(incarnation, path);
        let good = tombstone_path_allowed("run", "/home/cma/.p/t");
        proof {
            let text = "/home/cma/.p/t"@;
            assert(text.take(10) =~= "/home/cma/"@);
            assert(""@.len() == 0 && "."@.len() == 1 && "."@[0] == '.' && ".."@.len() == 2 && ".."@[1] == '.');
            assert forall |start: int, end: int| #[trigger] tombstone_component(text, start, end) implies
                !set![""@, "."@, ".."@].contains(text.subrange(start, end)) by {
                assert(text[12] == '/' && text[10] == '.' && text[11] == 'p' && text[13] == 't');
                assert((start == 10 && end == 12) || (start == 13 && end == 14));
                let name = text.subrange(start, end);
                assert(name.len() == end - start && name[0] == text[start]);
                if start == 10 { assert(name[1] == text[11]); }
                assert(name != ""@ && name != "."@ && name != ".."@);
            }
        }
        let no_run = tombstone_path_allowed("", "/home/cma/.p/t");
        let root = tombstone_path_allowed("run", "/home/cmb/.p/t");
        let parent = tombstone_path_allowed("run", "/home/cma/p/../t");
        let dot = tombstone_path_allowed("run", "/home/cma/./t");
        let empty = tombstone_path_allowed("run", "/home/cma/p//t");
        let home = tombstone_path_allowed("run", "/home/cma/");
        let control = tombstone_path_allowed("run", "/home/cma/p\n");
        let last_control = tombstone_path_allowed("r\u{9f}n", "/home/cma/.p/t");
        proof {
            assert("/home/cmb/.p/t"@.take(10)[8] == 'b' && "/home/cma/"@[8] == 'a');
            assert(tombstone_component("/home/cma/p/../t"@, 12, 14));
            assert("/home/cma/p/../t"@.subrange(12, 14) =~= ".."@);
            assert(tombstone_component("/home/cma/./t"@, 10, 11));
            assert("/home/cma/./t"@.subrange(10, 11) =~= "."@);
            assert(tombstone_component("/home/cma/p//t"@, 12, 12));
            assert("/home/cma/p//t"@.subrange(12, 12) =~= ""@);
            assert(tombstone_component("/home/cma/"@, 10, 10));
            assert("/home/cma/"@.subrange(10, 10) =~= ""@);
            assert("/home/cma/p\n"@[11] == '\n' && "r\u{9f}n"@[1] == '\u{9f}');
        }
        assert((any ==> incarnation@.len() > 0 && path@.take(10) == "/home/cma/"@) && good && !no_run && !root && !parent && !dot && !empty && !home && !control && !last_control); // checks tombstone_path_rule as directory-tombstone-path with workspace_directory_tombstones_client::a_tombstone_names_one_incarnation_and_one_path_under_the_home in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }

    /// The same two parents have one answer.
    proof fn a_tombstone_parent_has_one_answer<'a, H, F: Fn(&'a Option<H>, &'a Option<H>) -> bool>(
        expected: &TombstoneParentFacts<'a, H>, observed: &TombstoneParentFacts<'a, H>, same_home: F, one: bool, other: bool,
    )
        requires
            parent_home_answers(expected, observed, same_home),
            tombstone_parent_rule(expected, observed, same_home, one),
            tombstone_parent_rule(expected, observed, same_home, other),
        ensures
            one == other,
    {
    }

    pub fn clear_requires_every_confirmed_home<'a>(home: &str, confirmed: &'a [(&'a str, &'a str, &'a str)]) {
        let result = tombstone_clear_plan(home, confirmed);
        let ghost foreign = exists|i: int| 0 <= i < confirmed.len() && (#[trigger] confirmed[i]).0@ != home@;
        let ghost exact = match result {
            TombstoneClear::Empty => confirmed.len() == 0,
            TombstoneClear::Conflict => foreign,
            TombstoneClear::Pull(rows) => confirmed.len() > 0 && !foreign && rows@ == confirmed@,
        };
        let empty = tombstone_clear_plan("home", &[]);
        let mixed = tombstone_clear_plan("home", &[("home", "old", "/same"), ("other", "new", "/same")]);
        assert(exact && empty is Empty && mixed is Conflict); // checks tombstone_clear_plan_rule as directory-tombstone-clear with workspace_directory_tombstones_client::clear_requires_every_confirmed_home in workspace_directory_tombstones::confirmed_directories_keep_their_order_and_complete_identity
    }

    pub fn pending_directories_preserve_every_present_row(rows: &[Option<u64>]) {
        let selected = select_pending_tombstones(rows);
        let repeated = select_pending_tombstones(&[Some(7u64), None, Some(9u64), Some(7u64)]);
        proof { reveal_with_fuel(pending_tombstones_prefix, 5); }
        assert(selected@ == pending_tombstones_prefix(rows@, rows.len() as int) && repeated@ == seq![7u64, 9u64, 7u64]); // checks select_pending_tombstones_rule as directory-tombstone-pending with workspace_directory_tombstones_client::pending_directories_preserve_every_present_row in workspace_directory_tombstones::confirmed_directories_keep_their_order_and_complete_identity
    }

    pub fn tombstone_input_preserves_field_presence(rows: &[u64]) {
        let absent = tombstone_input::<u64>(None);
        let non_array = tombstone_input::<u64>(Some(None));
        let array = tombstone_input(Some(Some(rows)));
        assert(absent is Missing && non_array is WrongShape && (array matches TombstoneInput::Decode(original) && original == rows)); // checks tombstone_input_rule as directory-tombstone-input with workspace_directory_tombstones_client::tombstone_input_preserves_field_presence in workspace_directory_tombstones::confirmed_directories_keep_their_order_and_complete_identity
    }
}
