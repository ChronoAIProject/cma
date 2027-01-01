use super::metadata_policy::archive_metadata_rule;

verus! {
pub open spec fn archive_tree_identity_rule(expected: Seq<Entry>, observed: Seq<Entry>, equal: bool) -> bool {
    equal == (expected.len() == observed.len()
        && forall |i: int| 0 <= i < expected.len() ==> #[trigger] archive_entry_equal(&expected[i], &observed[i]))
}

pub open spec fn archive_entry_equal(expected: &Entry, observed: &Entry) -> bool {
    &&& archive_attribute_identity_rule(expected.attributes@, observed.attributes@, true)
    &&& archive_path_identity_rule(expected.path@, observed.path@, true)
    &&& archive_metadata_rule(&expected.metadata, &observed.metadata, true)
    &&& archive_kind_identity_rule(&expected.kind, &observed.kind, true)
}

pub open spec fn archive_entry_identity_rule(expected: &Entry, observed: &Entry, equal: bool) -> bool {
    equal == archive_entry_equal(expected, observed)
}

pub open spec fn archive_path_identity_rule(expected: Seq<String>, observed: Seq<String>, equal: bool) -> bool {
    equal == (expected.len() == observed.len()
        && forall |i: int| 0 <= i < expected.len() ==> (#[trigger] expected[i])@ == observed[i]@)
}

pub open spec fn archive_attribute_pair_equal(expected: &(String, String), observed: &(String, String)) -> bool {
    (expected.0@, expected.1@) == (observed.0@, observed.1@)
}

pub open spec fn archive_attribute_identity_rule(
    expected: Seq<(String, String)>, observed: Seq<(String, String)>, equal: bool,
) -> bool {
    equal == (expected.len() == observed.len()
        && forall |i: int| 0 <= i < expected.len() ==> #[trigger] archive_attribute_pair_equal(&expected[i], &observed[i]))
}

pub open spec fn archive_kind_identity_rule(expected: &Kind, observed: &Kind, equal: bool) -> bool {
    equal == match (expected, observed) {
        (Kind::Symlink { target: first }, Kind::Symlink { target: second }) => first@ == second@,
        (Kind::Symlink { .. }, _) | (_, Kind::Symlink { .. }) => false,
        _ => expected == observed,
    }
}

pub open spec fn restored_member_equal(expected: (&[String], &Kind), observed: (&[String], &Kind)) -> bool {
    archive_path_identity_rule(expected.0@, observed.0@, true)
        && archive_kind_identity_rule(expected.1, observed.1, true)
}

pub open spec fn restored_member_rule(expected: (&[String], &Kind), observed: (&[String], &Kind), equal: bool) -> bool {
    equal == restored_member_equal(expected, observed)
}

pub open spec fn restored_membership_rule(
    expected: Seq<(&[String], &Kind)>, observed: Seq<(&[String], &Kind)>, equal: bool,
) -> bool {
    equal == (expected.len() == observed.len()
        && forall |i: int| 0 <= i < expected.len() ==> #[trigger] restored_member_equal(expected[i], observed[i]))
}
}
