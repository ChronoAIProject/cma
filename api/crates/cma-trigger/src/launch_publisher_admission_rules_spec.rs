verus! {

pub open spec fn publisher_admission_definition_result(
    trigger: &str, public: &str, stored_trigger: &str, stored_public: Option<&str>, result: bool,
) -> bool {
    result == (trigger@ == stored_trigger@ && stored_public is Some && stored_public->0@ == public@)
}

pub open spec fn publisher_admission_revision_index_result(
    digests: &[&str], requested: &str, result: Option<usize>,
) -> bool {
    match result {
        None => forall|i: int| 0 <= i < digests.len() ==> (#[trigger] digests@[i])@ != requested@,
        Some(index) => {
            &&& index < digests.len()
            &&& digests@[index as int]@ == requested@
            &&& forall|i: int| index < i < digests.len() ==> (#[trigger] digests@[i])@ != requested@
        },
    }
}

pub open spec fn publisher_revision_field_value(
    field: PublisherRevisionField<'_>,
) -> (Option<Seq<char>>, Option<u64>, Option<bool>) {
    match field {
        PublisherRevisionField::Absent => (None, None, None),
        PublisherRevisionField::Text(value) => (Some(value@), None, None),
        PublisherRevisionField::Number(value) => (None, Some(value), None),
        PublisherRevisionField::Flag(value) => (None, None, Some(value)),
    }
}

pub open spec fn publisher_admission_authority_result(
    expected: &PublisherRevisionView<'_>, observed: &PublisherRevisionView<'_>, result: bool,
) -> bool {
    let live_identity = !observed.publisher_deleted
        && expected.publisher_deleted == observed.publisher_deleted
        && expected.trigger@ == observed.trigger@
        && expected.public@ == observed.public@
        && expected.owner@ == observed.owner@
        && expected.revision == observed.revision
        && expected.digest@ == observed.digest@
        && expected.published_at@ == observed.published_at@
        && expected.content.len() == observed.content.len();
    let same_content = forall|i: int| 0 <= i < expected.content.len() ==>
        publisher_revision_field_value(#[trigger] expected.content@[i]) == publisher_revision_field_value(observed.content@[i]);
    result == (live_identity && same_content)
}

}
