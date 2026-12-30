use cma_trigger::launch_store_document_rules::StoredNullable;
use cma_trigger::trigger_definition_document_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_archive_projection() {
    let legacy = archive_projection_matches(StoredNullable::Missing, None);
    assert(legacy); // checks archive_projection_result with check_archive_projection in trigger_service_cases::trigger_documents_preserve_legacy_archive_and_tombstone_boundaries
    let lost = archive_projection_matches(StoredNullable::Missing, Some("today"));
    assert(!lost);
    let malformed = archive_projection_matches(StoredNullable::InvalidType, None);
    assert(!malformed);
}

pub fn check_publisher_tombstone(deleted: bool, owner: &str, attribution: &str, version: Option<i64>) {
    let accepted = publisher_tombstone_valid(deleted, owner, attribution, version);
    assert(accepted && deleted ==> owner@ == attribution@ && version is Some && version->0 >= 1);
    let first = publisher_tombstone_valid(true, "deleted-account", "deleted-account", Some(1));
    assert(first); // checks publisher_tombstone_result with check_publisher_tombstone in trigger_service_cases::trigger_documents_preserve_legacy_archive_and_tombstone_boundaries
    let zero = publisher_tombstone_valid(true, "deleted-account", "deleted-account", Some(0));
    assert(!zero);
    let active = publisher_tombstone_valid(false, "owner", "deleted-account", None);
    assert(active);
}

pub fn check_revision_fence() {
    let legacy = revision_fence(RevisionFenceFlag::Missing, RevisionFenceTime::Missing);
    assert(legacy == Some(false));
    let enabled = revision_fence(RevisionFenceFlag::Enabled, RevisionFenceTime::DateTime);
    assert(enabled == Some(true)); // checks revision_fence_result with check_revision_fence in trigger_service_cases::trigger_documents_preserve_legacy_archive_and_tombstone_boundaries
    let malformed = revision_fence(RevisionFenceFlag::Enabled, RevisionFenceTime::InvalidType);
    assert(malformed is None);
}

pub fn check_publisher_revision_erasure(expected: PublisherRevisionKey<'_>, observed: Option<RetainedPublisherRevision<'_>>) {
    let verdict = publisher_revision_erasure(expected, observed);
    assert(verdict == Ok(true) ==> observed is Some
        && observed->0.identity.trigger@ == expected.trigger@
        && observed->0.identity.public@ == expected.public@
        && observed->0.identity.digest@ == expected.digest@);
    let absent = publisher_revision_erasure(
        PublisherRevisionKey { trigger: "trg", public: "pub", digest: "digest" },
        None,
    );
    assert(absent == Ok(false));
    let fenced = publisher_revision_erasure(
        PublisherRevisionKey { trigger: "trg", public: "pub", digest: "digest" },
        Some(RetainedPublisherRevision {
            identity: PublisherRevisionKey { trigger: "trg", public: "pub", digest: "digest" },
            publisher_deleted: false,
            erasure_fenced: true,
        }),
    );
    assert(fenced == Ok(true)); // checks publisher_revision_erasure_result with check_publisher_revision_erasure in publisher_erasure_evidence_requires_the_exact_revision
    assert("wrong"@ != "digest"@) by(compute);
    let wrong = publisher_revision_erasure(
        PublisherRevisionKey { trigger: "trg", public: "pub", digest: "digest" },
        Some(RetainedPublisherRevision {
            identity: PublisherRevisionKey { trigger: "trg", public: "pub", digest: "wrong" },
            publisher_deleted: true,
            erasure_fenced: true,
        }),
    );
    assert(wrong == Err(PublisherRevisionError::WrongIdentity));
}
}
