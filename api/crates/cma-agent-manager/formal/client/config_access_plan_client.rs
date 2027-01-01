use cma_agent_manager::{access_migration_agents, first_origin_values, retained_origins};
use vstd::prelude::*;

verus! {

pub fn check_migration_list(revision: u64, raw: &[String]) {
    let selected = access_migration_agents(revision, raw);
    assert((revision < 2 || revision > 9_223_372_036_854_775_807 || raw.len() == 0 || raw.len() > 64) ==> selected is None); // checks access_migration_agents_rule as access_migration_agents_rule with config_access_plan_client::check_migration_list in access_boundary::retained_access_boundaries
    let raw_wildcard = ["*".to_owned()];
    let mixed = ["*".to_owned(), "".to_owned()];
    let declined = access_migration_agents(1, &raw_wildcard);
    let mixed_declined = access_migration_agents(2, &mixed);
    let accepted = access_migration_agents(2, &raw_wildcard);
    proof {
        reveal_strlit("*");
        reveal_strlit("");
        assert(raw_wildcard@.len() == 1 && raw_wildcard@[0]@ == "*"@);
        assert(mixed@.len() == 2 && mixed@[1]@ == ""@);
        assert(vstd::utf8::encode_utf8(mixed@[1]@) =~= Seq::<u8>::empty());
    }
    assert(declined is None && mixed_declined is None && accepted is Some);
}

pub fn check_retained_origins() {
    let input = ["b".to_owned(), "a".to_owned(), "b".to_owned()];
    let selected = retained_origins(&input);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert(input@[0]@ == "b"@ && input@[1]@ == "a"@ && input@[2]@ == "b"@);
        let two = input@.drop_last();
        let one = two.drop_last();
        let empty = one.drop_last();
        assert(first_origin_values(empty) =~= Seq::<Seq<char>>::empty());
        assert(first_origin_values(one) =~= seq!["b"@]);
        assert(!seq!["b"@].contains("a"@));
        assert(first_origin_values(two) =~= seq!["b"@, "a"@]);
        assert(seq!["b"@, "a"@].contains("b"@));
        assert(first_origin_values(input@) =~= seq!["b"@, "a"@]);
    }
    assert(selected is Some && selected->0@.len() == 2 && selected->0@[0]@ == "b"@ && selected->0@[1]@ == "a"@); // checks retained_origins_rule as retained_origins_rule with config_access_plan_client::check_retained_origins in access_boundary::retained_access_boundaries
    let five = ["a".to_owned(), "b".to_owned(), "c".to_owned(), "d".to_owned(), "e".to_owned()];
    let declined = retained_origins(&five);
    proof {
        reveal_strlit("c");
        reveal_strlit("d");
        reveal_strlit("e");
        assert(five@[0]@ == "a"@ && five@[1]@ == "b"@ && five@[2]@ == "c"@);
        assert(five@[3]@ == "d"@ && five@[4]@ == "e"@);
        let four = five@.drop_last();
        let three = four.drop_last();
        let two = three.drop_last();
        let one = two.drop_last();
        assert(first_origin_values(one.drop_last()) =~= Seq::<Seq<char>>::empty());
        assert(first_origin_values(one) =~= seq!["a"@]);
        assert(!seq!["a"@].contains("b"@));
        assert(first_origin_values(two) =~= seq!["a"@, "b"@]);
        assert(!seq!["a"@, "b"@].contains("c"@));
        assert(first_origin_values(three) =~= seq!["a"@, "b"@, "c"@]);
        assert(!seq!["a"@, "b"@, "c"@].contains("d"@));
        assert(first_origin_values(four) =~= seq!["a"@, "b"@, "c"@, "d"@]);
        assert(!seq!["a"@, "b"@, "c"@, "d"@].contains("e"@));
        assert(first_origin_values(five@).len() == 5);
    }
    assert(declined is None);
}
}
