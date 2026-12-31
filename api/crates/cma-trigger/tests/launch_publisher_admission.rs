use cma_trigger::launch_publisher_admission_rules::{
    publisher_admission_authority, publisher_admission_definition,
    publisher_admission_revision_index, PublisherRevisionField, PublisherRevisionView,
};

#[test]
fn launch_publisher_admission_requires_the_latest_exact_live_revision() {
    assert!(publisher_admission_definition(
        "trigger",
        "public",
        "trigger",
        Some("public")
    ));
    assert!(!publisher_admission_definition(
        "trigger", "public", "trigger", None
    ));
    assert!(!publisher_admission_definition(
        "trigger",
        "public",
        "other",
        Some("public")
    ));
    assert!(!publisher_admission_definition(
        "trigger",
        "public",
        "trigger",
        Some("other")
    ));

    let retained = ["same", "same", "next"];
    assert_eq!(
        publisher_admission_revision_index(&retained, "same"),
        Some(1)
    );
    assert_eq!(
        publisher_admission_revision_index(&retained, "next"),
        Some(2)
    );
    assert_eq!(
        publisher_admission_revision_index(&retained, "unknown"),
        None
    );

    let retained = || PublisherRevisionView {
        trigger: "trigger",
        public: "public",
        owner: "publisher",
        revision: 3,
        digest: "digest",
        published_at: "date",
        publisher_deleted: false,
        content: vec![
            PublisherRevisionField::Absent,
            PublisherRevisionField::Number(2),
            PublisherRevisionField::Flag(true),
            PublisherRevisionField::Text("original"),
        ],
    };
    let expected = retained();
    assert!(publisher_admission_authority(&expected, &retained()));
    assert!(!publisher_admission_authority(
        &expected,
        &PublisherRevisionView {
            publisher_deleted: true,
            ..retained()
        }
    ));
    let mut changed = retained();
    changed.content[3] = PublisherRevisionField::Text("changed");
    assert!(!publisher_admission_authority(&expected, &changed));
    changed = retained();
    changed.content.swap(0, 1);
    assert!(!publisher_admission_authority(&expected, &changed));
    changed = retained();
    changed.content.push(PublisherRevisionField::Absent);
    assert!(!publisher_admission_authority(&expected, &changed));
    assert!(!publisher_admission_authority(
        &expected,
        &PublisherRevisionView {
            owner: "other",
            ..retained()
        }
    ));
}
