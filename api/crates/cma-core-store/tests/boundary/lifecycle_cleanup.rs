use super::retained_decisions::sandbox;
use cma_core_store::lifecycle_execution::cleanup::evidence_filter;
use cma_core_store::lifecycle_execution::cleanup_rules::{
    cleanup_aborts, cleanup_fences, cleanup_next, cleanup_parent_released, removal_evidence,
    removal_read, removal_refusal, start_refusal, BoxedRefusal, CleanupNext, CleanupResult,
    RemovalRead, RemovalRefusal, StartRefusal,
};
use layer2_core::sandbox::{store::sandbox_content_matches, SandboxWorkLease};
use mongodb::bson::{doc, Bson, Document};

#[test]
fn only_the_expected_parent_without_a_reuse_cleanup_is_released() {
    let released =
        |current, expected, reuse| cleanup_parent_released(current, expected, |l, r| l == r, reuse);
    assert!(released(1, 1, false));
    assert!(!released(1, 2, false));
    assert!(!released(1, 1, true));
    assert!(!released(1, 2, true));
}

#[test]
fn an_expected_sandbox_may_only_have_a_later_expiry() {
    let leased = |holder: &str, fence, expiry: &str| {
        let mut sandbox = sandbox();
        sandbox.work.lease = Some(SandboxWorkLease {
            holder: holder.into(),
            fence,
            expires_at: expiry.into(),
        });
        sandbox
    };
    let (earlier, later) = ("2030-01-01T00:00:04Z", "2030-01-01T00:00:05Z");
    let expected = leased("member-a", 7, earlier);
    let matches = |actual| sandbox_content_matches(Some(&actual), &expected);
    assert!(matches(leased("member-a", 7, earlier)));
    assert!(matches(leased("member-a", 7, later)));
    assert!(!matches(leased("member-a", 7, "2030-01-01T00:00:03Z")));
    assert!(!matches(leased("member-b", 7, later)));
    assert!(!matches(leased("member-a", 8, later)));
    assert!(!matches(leased("member-a", 7, "soon")));
    assert!(!matches(sandbox()));
    assert!(!sandbox_content_matches(None, &expected));

    // Equal records are refused as well when their expiry cannot be read.
    let unreadable = leased("member-a", 7, "soon");
    assert!(!sandbox_content_matches(Some(&unreadable), &unreadable));

    // A renewal does not hide another change.
    let mut changed = leased("member-a", 7, later);
    changed.owner.0.push('x');
    assert!(!matches(changed));
}

#[test]
fn a_removal_is_refused_by_what_still_holds_it() {
    assert!(cleanup_fences(false));
    assert!(!cleanup_fences(true));

    let reads: Vec<_> = (0..6).map_while(removal_read).collect();
    assert_eq!(
        reads,
        [
            RemovalRead::ReuseTombstones,
            RemovalRead::WorkspaceTombstones,
            RemovalRead::Agents,
            RemovalRead::Workspaces,
        ]
    );
    let refusals: Vec<_> = reads
        .iter()
        .map(|read| {
            assert_eq!(removal_refusal(*read, false), None);
            removal_refusal(*read, true).unwrap()
        })
        .collect();
    assert_eq!(
        refusals,
        [
            RemovalRefusal::Unavailable,
            RemovalRefusal::Unavailable,
            RemovalRefusal::Conflict,
            RemovalRefusal::Conflict,
        ]
    );

    for (boxed, refusal) in [
        (Some(BoxedRefusal::Conflict), StartRefusal::Conflict),
        (Some(BoxedRefusal::Other), StartRefusal::Unavailable),
        (None, StartRefusal::Unavailable),
    ] {
        assert_eq!(start_refusal(boxed), refusal);
    }
}

#[test]
fn every_result_has_one_continuation() {
    use CleanupNext::{Commit, Complete, Refuse, Retry};

    for (result, next, aborts) in [
        (CleanupResult::StartFailed { transient: true }, Retry, false),
        (
            CleanupResult::StartFailed { transient: false },
            Refuse,
            false,
        ),
        (CleanupResult::BodyApplied, Commit, false),
        (CleanupResult::BodyRefused, Refuse, true),
        (CleanupResult::BodyFailed { transient: true }, Retry, true),
        (CleanupResult::BodyFailed { transient: false }, Refuse, true),
        (CleanupResult::Committed, Complete, false),
        (CleanupResult::CommitAborted, Retry, false),
        (CleanupResult::CommitUnresolved, Refuse, false),
    ] {
        assert_eq!(cleanup_next(result), next, "{result:?}");
        assert_eq!(cleanup_aborts(result), aborts, "{result:?}");
    }
}

/// A removal is found by each of its stored forms alone, and by nothing that only looks like one.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn removal_evidence_is_found_at_every_path() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("lifecycle_cleanup_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let rows = db.collection::<Document>("rows");
    let found = async |read, row: &Document| {
        rows.delete_many(doc! {}).await.unwrap();
        rows.insert_one(row.clone()).await.unwrap();
        let filter = evidence_filter(removal_evidence(read), "sbx");
        rows.find_one(filter).await.unwrap().is_some()
    };
    let named = |sandbox: &str| {
        [
            doc! {"sandbox_id": sandbox},
            doc! {"record": {"seal": {"target": {"sandbox_id": sandbox}}}},
            doc! {"record": {"admission": {"sandbox_id": sandbox}}},
            doc! {"record": {"sandbox_id": sandbox}},
        ]
    };
    let marks = [
        "channel_reuse_cleanup_execution",
        "owned_workspace_cleanup_admission_v1",
    ];
    for read in [
        RemovalRead::ReuseTombstones,
        RemovalRead::WorkspaceTombstones,
    ] {
        for (own, retained) in named("sbx").iter().zip([true, true, true, false]) {
            assert_eq!(found(read, own).await, retained, "{read:?} {own}");
        }
        for foreign in named("other") {
            assert!(!found(read, &foreign).await, "{read:?} {foreign}");
        }
    }
    for read in [RemovalRead::Agents, RemovalRead::Workspaces] {
        for (own, parent) in named("sbx").iter().zip([true, false, false, true]) {
            assert!(!found(read, own).await, "{read:?} {own}");
            for mark in marks {
                for value in [Bson::Null, doc! {"id": 1}.into()] {
                    let mut marked = own.clone();
                    marked.insert(mark, value);
                    assert_eq!(found(read, &marked).await, parent, "{read:?} {marked}");
                }
            }
        }
        for mut foreign in named("other") {
            for mark in marks {
                foreign.insert(mark, Bson::Null);
            }
            assert!(!found(read, &foreign).await, "{read:?} {foreign}");
        }
    }
    db.drop().await.unwrap();
}
