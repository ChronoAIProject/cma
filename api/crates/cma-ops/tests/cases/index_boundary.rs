use cma_ops::ledger_indexes::{complete_name, AuthorityUnavailable};
use mongodb::bson::doc;

#[test]
fn index_requires_one_ordered_full_match_and_a_bounded_name() {
    let keys = doc! {"workspace_id": 1, "_id": 1};
    let name = "é".repeat(64);
    let eligible = doc! {"key": keys.clone(), "name": &name, "unique": false};
    let unrelated = doc! {"key": {"_id": 1, "workspace_id": 1}, "name": "other"};
    assert_eq!(
        complete_name(&[unrelated.clone(), eligible.clone()], &keys),
        Ok(name)
    );
    assert_eq!(
        complete_name(&[unrelated], &keys),
        Err(AuthorityUnavailable)
    );

    let partial = doc! {"key": keys.clone(), "name": "filtered", "sparse": true};
    assert_eq!(
        complete_name(std::slice::from_ref(&partial), &keys),
        Err(AuthorityUnavailable)
    );
    assert_eq!(
        complete_name(&[partial, eligible], &keys),
        Err(AuthorityUnavailable)
    );

    for bad_name in ["é".repeat(65), "index\u{0085}".to_owned(), String::new()] {
        let index = doc! {"key": keys.clone(), "name": bad_name};
        assert_eq!(complete_name(&[index], &keys), Err(AuthorityUnavailable));
    }

    let complete = doc! {"key": keys.clone(), "name": "complete", "background": true};
    assert_eq!(
        complete_name(std::slice::from_ref(&complete), &keys),
        Ok("complete".into())
    );
    let mut explicit = complete.clone();
    explicit.extend(doc! {"sparse": false, "hidden": false});
    assert_eq!(complete_name(&[explicit], &keys), Ok("complete".into()));
    for forbidden in [
        doc! {"partialFilterExpression": {"state": "ready"}},
        doc! {"hidden": true},
        doc! {"sparse": null},
        doc! {"hidden": "false"},
        doc! {"unique": "true"},
    ] {
        let mut ineligible = complete.clone();
        ineligible.extend(forbidden);
        assert_eq!(
            complete_name(&[ineligible], &keys),
            Err(AuthorityUnavailable)
        );
    }
}
