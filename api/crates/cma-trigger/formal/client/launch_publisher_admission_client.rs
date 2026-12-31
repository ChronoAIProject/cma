use cma_trigger::launch_publisher_admission_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_publisher_admission_definition() {
    let missing = publisher_admission_definition("trigger", "public", "trigger", None);
    assert(!missing); // checks publisher_admission_definition_result with check_publisher_admission_definition in launch_publisher_admission_requires_the_latest_exact_live_revision
    let matching = publisher_admission_definition("trigger", "public", "trigger", Some("public"));
    assert(matching);
    assert("another"@ != "public"@) by(compute);
    let foreign = publisher_admission_definition("trigger", "public", "trigger", Some("another"));
    assert(!foreign);
}

pub fn check_publisher_admission_revision_index(requested: &str) {
    assert("same"@ != "next"@) by(compute);
    let revisions: [&str; 3] = ["same", "same", "next"];
    let latest = publisher_admission_revision_index(&revisions, "same");
    assert(latest == Some(1usize)); // checks publisher_admission_revision_index_result with check_publisher_admission_revision_index in launch_publisher_admission_requires_the_latest_exact_live_revision
    let chosen = publisher_admission_revision_index(&revisions, "next");
    assert(chosen == Some(2usize));
    let empty: [&str; 0] = [];
    let absent = publisher_admission_revision_index(&empty, requested);
    assert(absent is None);
}

fn retained(text: &str) -> (result: PublisherRevisionView<'_>)
    ensures result.trigger@ == "trigger"@, result.public@ == "public"@,
        result.owner@ == "publisher"@, result.revision == 3u32,
        result.digest@ == "digest"@, result.published_at@ == "date"@,
        !result.publisher_deleted, result.content@.len() == 1,
        publisher_revision_field_value(result.content@[0]) == (Some(text@), None, None),
{
    let mut content = Vec::new();
    content.push(PublisherRevisionField::Text(text));
    PublisherRevisionView {
        trigger: "trigger", public: "public", owner: "publisher", revision: 3,
        digest: "digest", published_at: "date", publisher_deleted: false, content,
    }
}

pub fn check_publisher_admission_authority() {
    assert("original prompt"@ != "changed prompt"@) by(compute);
    let expected = retained("original prompt");
    let changed = retained("changed prompt");
    let drift = publisher_admission_authority(&expected, &changed);
    assert(!drift); // checks publisher_admission_authority_result with check_publisher_admission_authority in launch_publisher_admission_requires_the_latest_exact_live_revision
    let same = publisher_admission_authority(&expected, &expected);
    assert(same);
    let mut erased = retained("original prompt");
    erased.publisher_deleted = true;
    let blocked = publisher_admission_authority(&expected, &erased);
    assert(!blocked);
}

}
