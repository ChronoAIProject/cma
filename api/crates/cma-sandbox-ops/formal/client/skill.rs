use cma_sandbox_ops::skill_rules::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {
pub fn check_skill_id_rule(id: &[u8]) {
    let accepted = skill_id(id);
    assert(accepted ==> 1 <= id@.len() <= 64);
    let safe = &[b'a', b'_', b'9'];
    let invalid = &[b'.'];
    let accepted = skill_id(safe);
    assert(accepted); // checks skill_id_rule with check_skill_id_rule in skill::skill_id_rule
    let refused = skill_id(invalid);
    assert(!refused);
}
pub fn check_skill_decimal_rule(digits: &[u8]) {
    let accepted = skill_decimal(digits);
    assert(accepted && digits@.len() > 1 ==> digits@[0] != b'0');
    let zero = &[b'0'];
    let padded = &[b'0', b'9'];
    let accepted = skill_decimal(zero);
    assert(accepted); // checks skill_decimal_rule with check_skill_decimal_rule in skill::skill_decimal_rule
    let refused = skill_decimal(padded);
    assert(!refused);
}
pub fn check_skill_release_rule(bytes: &[u8]) {
    let accepted = skill_release(bytes);
    assert(accepted ==> 3 <= bytes@.len() <= 20);
    let basic = &[b'0', b'.', b'9'];
    let valid = skill_release(basic);
    assert(valid);
    let padded = &[b'0', b'0', b'.', b'9'];
    let invalid = skill_release(padded);
    assert(!invalid);
    let second_dot = &[b'1', b'.', b'2', b'.', b'3'];
    let invalid = skill_release(second_dot);
    assert(!invalid); // checks skill_release_rule with check_skill_release_rule in skill::skill_release_rule
}
pub fn check_skill_tag_rule(version: &[u8]) {
    let accepted = skill_tag(version);
    assert(accepted ==> 2 <= version@.len() <= 51 && version@[0] == b'@');
    let tag = &[b'@', b'a', b'0'];
    let digit_first = &[b'@', b'0'];
    let accepted = skill_tag(tag);
    assert(accepted); // checks skill_tag_rule with check_skill_tag_rule in skill::skill_tag_rule
    let refused = skill_tag(digit_first);
    assert(!refused);
}
pub fn check_skill_name_rule() {
    proof {
        reveal_strlit(" a");
        reveal_strlit("a b");
        assert(" a"@ =~= seq![' ', 'a']);
        assert("a b"@ =~= seq!['a', ' ', 'b']);
        is_ascii_spec_bytes(" a");
        is_ascii_spec_bytes("a b");
        assert(" a".spec_bytes() =~= seq![b' ', b'a']);
        assert("a b".spec_bytes() =~= seq![b'a', b' ', b'b']);
    }
    let ordinary = skill_name("a b");
    let edge = skill_name(" a");
    assert(ordinary && !edge); // checks skill_name_rule with check_skill_name_rule in skill::skill_name_rule
}
pub fn check_skill_request_rule(id: &[u8], version: Option<&[u8]>) {
    let unsupported = skill_request(false, id, version);
    assert(unsupported is UnsupportedSource);
    let id = &[b'a'];
    let tag = &[b'@', b'a'];
    let bad = &[b'a'];
    let accepted = skill_request(true, id, Some(tag));
    assert(accepted is Accepted);
    let refused = skill_request(true, id, Some(bad));
    assert(refused is InvalidVersion); // checks skill_request_rule with check_skill_request_rule in skill::skill_request_rule
    let unpinned = skill_request(true, id, None);
    assert(unpinned is Unpinned);
}
pub fn check_skill_limit_rule(count: usize) {
    let result = skill_limit(count);
    assert(result ==> count <= 32);
    let accepted = skill_limit(32);
    assert(accepted);
    let refused = skill_limit(33);
    assert(!refused); // checks skill_limit_rule with check_skill_limit_rule in skill::skill_limit_rule
}
pub fn check_skill_material_rule() {
    proof {
        reveal_strlit("x");
        assert("x"@ =~= seq!['x']);
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![b'x']);
        reveal_strlit("1.2");
        assert("1.2"@ =~= seq!['1', '.', '2']);
        is_ascii_spec_bytes("1.2");
        assert("1.2".spec_bytes() =~= seq![b'1', b'.', b'2']);
    }
    let digest = [b'a'; 64];
    let row = OrnnPersisted { source_is_ornn: true, id: "x", name: None, release: "1.2", digest: &digest };
    let good = skill_material(&row);
    let foreign = OrnnPersisted { source_is_ornn: false, ..row };
    let refused = skill_material(&foreign);
    assert(good && !refused); // checks skill_material_rule with check_skill_material_rule in skill::persisted_material_validates_the_whole_roster
}
pub fn check_skill_count_rule(requested: usize, selected: usize) {
    let result = skill_count(requested, selected);
    assert(result ==> requested == selected);
    let accepted = skill_count(2, 2);
    assert(accepted);
    let refused = skill_count(2, 1);
    assert(!refused); // checks skill_count_rule with check_skill_count_rule in skill::skill_count_rule
}
pub fn check_skill_pin_rule() {
    proof {
        reveal_strlit("1.2");
        assert("1.2"@ =~= seq!['1', '.', '2']);
        is_ascii_spec_bytes("1.2");
        assert("1.2".spec_bytes() =~= seq![b'1', b'.', b'2']);
    }
    let original = [b'1', b'.', b'3'];
    let wanted = OrnnReference { source_is_ornn: true, id: "a", version: Some(&original) };
    let got = SelectedOrnnSkill { source_is_ornn: true, id: "a", release: "1.2" };
    let intact = skill_pin(&OrnnReference { version: None, ..wanted }, &got);
    let different = skill_pin(&wanted, &got);
    assert(intact && !different); // checks skill_pin_rule with check_skill_pin_rule in skill::selected_roster_preserves_first_reference_error
}
pub fn check_runtime_skill_rule(actual: &str, expected: &str) {
    let result = runtime_skill("a", "a", Some("1.2"), "1.2", actual, expected);
    assert(result ==> actual@ == expected@);
    let accepted = runtime_skill("a", "a", Some("1.2"), "1.2", "a", "a");
    assert(accepted);
    let refused = runtime_skill("a", "a", Some("1.2"), "1.2", "a", "b");
    assert(!refused); // checks runtime_skill_rule with check_runtime_skill_rule in skill::runtime_skill_rule
}
pub fn check_skill_url_rule(bytes: usize, fragment_absent: bool) {
    let result = skill_url(bytes, true, true, true, fragment_absent);
    assert(result ==> bytes <= 2048);
    let accepted = skill_url(2048, true, true, true, true);
    assert(accepted);
    let refused = skill_url(2048, true, true, true, false);
    assert(!refused); // checks skill_url_rule with check_skill_url_rule in skill::skill_url_rule
}
pub fn check_skill_origin_rule(raw: &str, canonical: &str, scheme: &str, path: &str) {
    let result = skill_origin(20, raw, canonical, scheme, true, true, true, path, true, true);
    assert(result ==> scheme@ == "https"@ && path@ == "/"@);
    let accepted = skill_origin(20, "https://a", "https://a", "https", true, true, true, "/", true, true);
    assert(accepted);
    let refused = skill_origin(21, "https://a/", "https://a", "https", true, true, true, "/", true, true);
    assert(!refused); // checks skill_origin_rule with check_skill_origin_rule in skill::skill_origin_rule
}
pub fn check_lineage_rule(facts: LineageFacts<'_>) {
    let ghost owner = facts.owner;
    let ghost worktree_owner = facts.worktree_owner;
    let result = lineage_valid(facts);
    assert(result ==> owner@ == worktree_owner@); // checks lineage_rule with check_lineage_rule in skill::lineage_rule
    proof { reveal_strlit(""); }
    let admitted = lineage_valid(LineageFacts {
        agent: "agent", agent_sandbox: "sandbox", agent_workspace: "workspace", agent_worktree: "worktree",
        owner: "owner", sandbox: "sandbox", sandbox_owner: "owner",
        workspace: "workspace", workspace_sandbox: "sandbox", workspace_owner: "owner",
        worktree: "worktree", worktree_workspace: "workspace", worktree_sandbox: "sandbox",
        worktree_owner: "owner", worktree_agent: Some("agent"), actual_path: "/home/.worktrees/wt-1", expected_path: "/home/.worktrees/wt-1", branch_matches: true,
        resolved_commit: None, base_commit: "", no_runtime_effects: true, same_lifecycle: true,
    });
    assert(admitted);
    let refused = lineage_valid(LineageFacts {
        agent: "agent", agent_sandbox: "sandbox", agent_workspace: "workspace", agent_worktree: "worktree",
        owner: "owner", sandbox: "sandbox", sandbox_owner: "owner",
        workspace: "workspace", workspace_sandbox: "sandbox", workspace_owner: "owner",
        worktree: "worktree", worktree_workspace: "workspace", worktree_sandbox: "sandbox",
        worktree_owner: "foreign", worktree_agent: Some("agent"), actual_path: "/home/.worktrees/wt-1", expected_path: "/home/.worktrees/wt-1", branch_matches: true,
        resolved_commit: Some("commit"), base_commit: "commit", no_runtime_effects: false, same_lifecycle: false,
    });
    assert(!refused);
}

pub fn check_default_warm_skill_call_rule(count: usize) {
    let observed = default_warm_skill_call(count);
    let empty = default_warm_skill_call(0);
    let singleton = default_warm_skill_call(1);
    assert((observed is Ok <==> count == 0) && empty is Ok && singleton is Err); // checks default_warm_skill_call_rule with check_default_warm_skill_call_rule in skill::default_warm_skill_call_rule
    assert(singleton->Err_0@ == "public warm skill source is not composed"@);
    assert(observed is Err ==> observed->Err_0@ == "public warm skill source is not composed"@);
}
}

verus! {

pub fn check_ornn_roster_duplicate_rule(id: &str) {
    let rows = [
        OrnnReference { source_is_ornn: true, id, version: None },
        OrnnReference { source_is_ornn: true, id, version: None },
    ];
    let duplicate = ornn_roster_duplicate(&rows, 1);
    assert(duplicate); // checks ornn_roster_duplicate_rule with check_ornn_roster_duplicate_rule in skill::resolved_reference_roster_checks_every_entry_before_credentials
    let first = ornn_roster_duplicate(&rows, 0);
    assert(!first);
}

pub fn check_ornn_roster_rule() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![b'a']);
    }
    let first = OrnnReference { source_is_ornn: true, id: "a", version: None };
    let repeated = OrnnReference { source_is_ornn: true, id: "a", version: None };
    let invalid_version = [b'@', b'9'];
    let bad = OrnnReference { source_is_ornn: true, id: "a", version: Some(&invalid_version) };
    let repeated_rows = [first, repeated];
    let duplicated = ornn_roster(&repeated_rows);
    proof {
        assert(repeated_rows@.len() == 2);
        assert(repeated_rows@[0] == first && repeated_rows@[1] == repeated);
        assert(repeated_rows@[0].id@ == repeated_rows@[1].id@);
        assert(exists|j: int| 0 <= j < 1 && (#[trigger] repeated_rows@[j]).id@ == repeated_rows@[1].id@) by {
            assert(repeated_rows@[0].id@ == repeated_rows@[1].id@);
        };
        assert(ornn_roster_row_valid(repeated_rows@[0]));
        assert(ornn_roster_row_valid(repeated_rows@[1]));
        assert(!ornn_roster_row_admitted(repeated_rows@, 1));
        assert(!(forall|j: int| 0 <= j < repeated_rows@.len() ==> ornn_roster_row_admitted(repeated_rows@, j))) by {
            if forall|j: int| 0 <= j < repeated_rows@.len() ==> ornn_roster_row_admitted(repeated_rows@, j) {
                assert(ornn_roster_row_admitted(repeated_rows@, 1));
            }
        };
    }
    assert(duplicated == OrnnRoster::Duplicate(1)); // checks ornn_roster_rule with check_ornn_roster_rule in skill::resolved_reference_roster_checks_every_entry_before_credentials
    let malformed_rows = [first, bad];
    let invalid = ornn_roster(&malformed_rows);
    proof {
        assert(malformed_rows@.len() == 2);
        assert(malformed_rows@[0] == first && malformed_rows@[1] == bad);
        assert(bad.version.unwrap()@ =~= seq![b'@', b'9']);
        assert(exists|j: int| 0 <= j < 1 && (#[trigger] malformed_rows@[j]).id@ == malformed_rows@[1].id@) by {
            assert(malformed_rows@[0].id@ == malformed_rows@[1].id@);
        };
        assert(ornn_roster_row_valid(malformed_rows@[0]));
        assert(!ornn_roster_row_valid(malformed_rows@[1]));
        assert(!ornn_roster_row_admitted(malformed_rows@, 1));
        assert(!(forall|j: int| 0 <= j < malformed_rows@.len() ==> ornn_roster_row_admitted(malformed_rows@, j))) by {
            if forall|j: int| 0 <= j < malformed_rows@.len() ==> ornn_roster_row_admitted(malformed_rows@, j) {
                assert(ornn_roster_row_admitted(malformed_rows@, 1));
            }
        };
    }
    assert(invalid == OrnnRoster::Invalid(1, SkillRequest::InvalidVersion));
    let empty = ornn_roster(&[]);
    assert(empty == OrnnRoster::Empty);
}

}

verus! {

pub fn check_ornn_persisted_duplicate_rule() {
    let digest = [b'a'; 64];
    let first = OrnnPersisted { source_is_ornn: true, id: "x", name: None, release: "1.2", digest: &digest };
    let rows = [first, first];
    let duplicate = ornn_persisted_duplicate(&rows, 1);
    assert(duplicate); // checks ornn_persisted_duplicate_rule with check_ornn_persisted_duplicate_rule in skill::persisted_material_validates_the_whole_roster
}

pub fn check_ornn_persisted_roster_rule() {
    let empty = ornn_persisted_roster(&[]);
    assert(empty == OrnnPersistedRoster::Admit);
    let digest = [b'a'; 64];
    let invalid = OrnnPersisted { source_is_ornn: false, id: "x", name: None, release: "1.2", digest: &digest };
    let rows = [invalid];
    let result = ornn_persisted_roster(&rows);
    proof {
        assert(rows@.len() == 1);
        assert(rows@[0] == invalid);
        assert(!ornn_material_qualified(&rows@[0]));
        assert(!ornn_persisted_admitted(rows@, 0));
        assert(!(forall|i: int| 0 <= i < rows@.len() ==> ornn_persisted_admitted(rows@, i))) by {
            if forall|i: int| 0 <= i < rows@.len() ==> ornn_persisted_admitted(rows@, i) {
                assert(ornn_persisted_admitted(rows@, 0));
            }
        };
    }
    assert(result == OrnnPersistedRoster::Invalid(0)); // checks ornn_persisted_roster_rule with check_ornn_persisted_roster_rule in skill::persisted_material_validates_the_whole_roster
}

}

verus! {

pub fn check_ornn_selection_rule() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@ =~= seq!['a']);
        assert("b"@ =~= seq!['b']);
        is_ascii_spec_bytes("a");
        is_ascii_spec_bytes("b");
        assert("a".spec_bytes() =~= seq![b'a']);
        assert("b".spec_bytes() =~= seq![b'b']);
    }
    let wanted = [OrnnReference { source_is_ornn: true, id: "a", version: None }];
    let foreign = [SelectedOrnnSkill { source_is_ornn: true, id: "b", release: "1.2" }];
    let result = ornn_selection(&wanted, &foreign);
    proof {
        assert(!ornn_selection_admitted(wanted@, foreign@, 0));
        assert(!(forall|j: int| 0 <= j < wanted.len() ==> ornn_selection_admitted(wanted@, foreign@, j))) by {
            if forall|j: int| 0 <= j < wanted.len() ==> ornn_selection_admitted(wanted@, foreign@, j) {
                assert(ornn_selection_admitted(wanted@, foreign@, 0));
            }
        };
    }
    assert(result == OrnnSelection::Changed(0)); // checks ornn_selection_rule with check_ornn_selection_rule in skill::selected_roster_preserves_first_reference_error
    let too_few = ornn_selection(&wanted, &[]);
    assert(too_few == OrnnSelection::CountChanged);
}

}
