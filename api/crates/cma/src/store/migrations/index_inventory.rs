//! Bounded inventory for an exact reviewed, additive index.

use mongodb::{
    bson::{doc, Document},
    Database,
};

use super::Result;

pub(super) async fn strict_pending(
    database: &Database,
    collection: &str,
    desired: &Document,
) -> Result<Vec<Document>> {
    strict_pending_if_present(database, collection, desired)
        .await?
        .ok_or("Query index inventory unavailable")
}

pub(in crate::store) async fn strict_pending_if_present(
    database: &Database,
    collection: &str,
    desired: &Document,
) -> Result<Option<Vec<Document>>> {
    let response = database
        .run_command(doc! {
            "listIndexes": collection,
            "cursor": {"batchSize": 64},
            "maxTimeMS": 5000_i32,
        })
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) if matches!(&*error.kind, mongodb::error::ErrorKind::Command(command) if command.code == 26) =>
        {
            return Ok(None);
        }
        Err(_) => return Err("Query index inventory unavailable"),
    };
    crate::store::agent_log_segments::capture::preview_budget::catalog_response(&response)?;
    strict_missing(&entries(&response)?, desired).map(Some)
}

pub(in crate::store) fn entries(response: &Document) -> Result<Vec<Document>> {
    let cursor = response
        .get_document("cursor")
        .map_err(|_| "Query index cursor malformed")?;
    if cursor
        .get_i64("id")
        .or_else(|_| cursor.get_i32("id").map(i64::from))
        .map_err(|_| "Query index cursor id malformed")?
        != 0
    {
        return Err("Query index inventory exceeds bound");
    }
    let existing = cursor
        .get_array("firstBatch")
        .map_err(|_| "Query index batch malformed")?
        .iter()
        .map(|value| {
            value
                .as_document()
                .cloned()
                .ok_or("Query index entry malformed")
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(existing)
}

pub(super) fn strict_missing(existing: &[Document], desired: &Document) -> Result<Vec<Document>> {
    if existing
        .iter()
        .any(|index| index.get_str("name").ok() == Some("_id_") && index.contains_key("collation"))
    {
        return Err("Query collection has an unreviewed default collation");
    }
    let mut matches = existing.iter().filter(|index| {
        index.get("name") == desired.get("name")
            || same_keys(
                index.get_document("key").ok(),
                desired.get_document("key").ok(),
            )
    });
    let Some(index) = matches.next() else {
        return Ok(vec![desired.clone()]);
    };
    if matches.next().is_some()
        || index.get("name") != desired.get("name")
        || !same_keys(
            index.get_document("key").ok(),
            desired.get_document("key").ok(),
        )
        || desired
            .iter()
            .any(|(key, value)| key != "key" && index.get(key) != Some(value))
        || index
            .keys()
            .any(|key| !["v", "ns"].contains(&key.as_str()) && !desired.contains_key(key))
    {
        return Err("Query index key or option drift");
    }
    Ok(Vec::new())
}

fn same_keys(left: Option<&Document>, right: Option<&Document>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.iter().eq(right.iter()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidate_partial_filter_is_compared_exactly() {
        let index =
            doc! {"name":"pending","key":{"ready":1},"partialFilterExpression":{"pending":true}};
        assert!(strict_missing(std::slice::from_ref(&index), &index)
            .unwrap()
            .is_empty());
        for partial in [None, Some(doc! {"pending":false})] {
            let mut drift = index.clone();
            drift.remove("partialFilterExpression");
            if let Some(partial) = partial {
                drift.insert("partialFilterExpression", partial);
            }
            assert!(strict_missing(&[drift], &index).is_err());
        }
    }
    #[test]
    fn generic_inventory_refuses_drift_and_reconciles_exact_indexes() {
        for index in [
            doc! {"name":"time_desc","key":{"at":-1,"_id":-1}},
            doc! {"name":"owner_state","key":{"owner":1,"state":1}},
        ] {
            assert_eq!(strict_missing(&[], &index).unwrap(), vec![index.clone()]);
            assert!(strict_missing(std::slice::from_ref(&index), &index)
                .unwrap()
                .is_empty());
            for (key, value) in [
                ("unique", mongodb::bson::Bson::Boolean(true)),
                ("hidden", true.into()),
                ("expireAfterSeconds", 5.into()),
                ("collation", doc! {"locale":"en"}.into()),
            ] {
                let mut drift = index.clone();
                drift.insert(key, value);
                assert!(strict_missing(&[drift], &index).is_err());
            }
            assert!(strict_missing(&[index.clone(), index.clone()], &index).is_err());
            assert!(strict_missing(
                &[doc! {"name":"_id_","key":{"_id":1},"collation":{"locale":"en"}}],
                &index
            )
            .is_err());
        }
    }

    use mongodb::bson::Bson;

    #[test]
    fn index_cursor_requires_complete_document_batch() {
        assert_eq!(entries(&doc! {}), Err("Query index cursor malformed"));
        assert_eq!(
            entries(&doc! {"cursor": false}),
            Err("Query index cursor malformed")
        );
        assert_eq!(
            entries(&doc! {"cursor": {"firstBatch": false}}),
            Err("Query index cursor id malformed")
        );
        for invalid in [Bson::Null, Bson::Double(0.0), Bson::String("0".into())] {
            assert_eq!(
                entries(&doc! {"cursor":{"id":invalid,"firstBatch":[]}}),
                Err("Query index cursor id malformed")
            );
        }
        for id in [Bson::Int32(0), Bson::Int64(0)] {
            assert_eq!(
                entries(&doc! {"cursor": {"id": id.clone(), "firstBatch": []}}),
                Ok(vec![])
            );
            assert_eq!(
                entries(&doc! {"cursor": {"id": id.clone()}}),
                Err("Query index batch malformed")
            );
            let rows = vec![
                doc! {"name":"first","key":{"a":1}},
                doc! {"name":"second","key":{"b":-1}},
            ];
            assert_eq!(
                entries(&doc! {"cursor":{"id":id,"firstBatch":rows.clone()}}),
                Ok(rows)
            );
        }
        for id in [
            Bson::Int32(-1),
            Bson::Int64(1),
            Bson::Int32(i32::MAX),
            Bson::Int64(i64::MIN),
        ] {
            assert_eq!(
                entries(&doc! {"cursor":{"id":id,"firstBatch":[false]}}),
                Err("Query index inventory exceeds bound")
            );
        }
        assert_eq!(
            entries(&doc! {"cursor":{"id":0_i64,"firstBatch":false}}),
            Err("Query index batch malformed")
        );
        assert_eq!(
            entries(&doc! {"cursor":{"id":0_i64,"firstBatch":[{"name":"valid"},false]}}),
            Err("Query index entry malformed")
        );

        assert_eq!(
            entries(&doc! {"cursor":{"id": "0", "firstBatch":[null]}}),
            Err("Query index cursor id malformed")
        );
        assert_eq!(
            entries(&doc! {"cursor":{"id":i64::MAX,"nextBatch":[]}}),
            Err("Query index inventory exceeds bound")
        );
        assert_eq!(
            entries(&doc! {"cursor":{"id":0_i64,"nextBatch":[{"row":7}]}}),
            Err("Query index batch malformed")
        );
        assert_eq!(
            entries(&doc! {"cursor":{"id":0_i64,"firstBatch":[{"row":1},null,{"row":2}]}}),
            Err("Query index entry malformed")
        );
        let first = doc! {"key": {"later": -1, "earlier": 1}, "name": "first"};
        let retained = entries(&doc! {
            "ignored": true,
            "cursor": {
                "id": 0_i32,
                "nextBatch": "ignored",
                "firstBatch": [first.clone(), doc! {}, first.clone()],
            },
        })
        .unwrap();
        assert_eq!(retained, vec![first.clone(), doc! {}, first]);
        assert_eq!(
            retained[0]
                .get_document("key")
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["later", "earlier"]
        );

        // The adapter's requested batchSize is a server input. This parser checks the cursor id.
        let rows: Vec<_> = (0_i32..65).map(|row| doc! {"row": row}).collect();
        assert_eq!(
            entries(&doc! {"cursor": {"id":0_i64, "firstBatch":rows.clone()}}),
            Ok(rows)
        );
    }

    #[test]
    fn strict_indexes_preserve_key_order_and_options() {
        let desired = doc! {"name":"mixed","key":{"owner":1,"status":-1},"partialFilterExpression":{"pending":true}};
        let unrelated = doc! {"name":"different","key":{"created":1}};
        assert_eq!(
            strict_missing(std::slice::from_ref(&unrelated), &desired),
            Ok(vec![desired.clone()])
        );
        let mut accepted = desired.clone();
        accepted.insert("v", 2);
        accepted.insert("ns", "fixture.records");
        assert_eq!(
            strict_missing(&[unrelated.clone(), accepted], &desired),
            Ok(vec![])
        );
        let mut reordered = desired.clone();
        reordered.insert("key", doc! {"status":-1,"owner":1});
        let mut renamed = desired.clone();
        renamed.insert("name", "other");
        let mut changed = desired.clone();
        changed.insert("partialFilterExpression", doc! {"pending":false});
        let mut unknown_option = desired.clone();
        unknown_option.insert("unique", true);
        for row in [reordered, renamed, changed, unknown_option] {
            assert_eq!(
                strict_missing(&[unrelated.clone(), row], &desired),
                Err("Query index key or option drift")
            );
        }
        assert_eq!(
            strict_missing(&[desired.clone(), desired.clone()], &desired),
            Err("Query index key or option drift")
        );
        let id = doc! {"name":"_id_","key":{"_id":1},"collation":{"locale":"en"}};
        assert_eq!(
            strict_missing(&[id.clone(), desired.clone()], &desired),
            Err("Query collection has an unreviewed default collation")
        );
        assert_eq!(
            strict_missing(&[desired.clone(), desired.clone(), id], &desired),
            Err("Query collection has an unreviewed default collation")
        );

        let drift = Err("Query index key or option drift");
        let mut name_only = desired.clone();
        name_only.remove("key");
        let mut keys_only = desired.clone();
        keys_only.remove("name");
        let mut wrong_value = desired.clone();
        wrong_value.insert("key", doc! {"owner": 1, "status": 1});
        let mut missing_option = desired.clone();
        missing_option.remove("partialFilterExpression");
        for row in [
            name_only.clone(),
            keys_only.clone(),
            wrong_value,
            missing_option,
        ] {
            assert_eq!(strict_missing(&[row], &desired), drift);
        }
        // Missing keys never match, even when both names agree.
        assert_eq!(
            strict_missing(std::slice::from_ref(&name_only), &name_only),
            drift
        );
        // A matching row cannot hide a later conflict on either dimension.
        for conflict in [name_only, keys_only] {
            assert_eq!(
                strict_missing(&[desired.clone(), conflict], &desired),
                drift
            );
        }
    }

    #[test]
    fn strict_index_keys_compare_positions_and_bson_values() {
        let desired = doc! {"name":"compound","key":{"a":1_i32,"b":-1_i32,"c":"hashed"}};
        let drift = Err("Query index key or option drift");
        for keys in [
            doc! {"a":1_i32,"b":-1_i32},
            doc! {"a":1_i32,"b":-1_i32,"c":"hashed","d":1_i32},
            doc! {"a":1_i32,"c":"hashed","b":-1_i32},
            doc! {"a":1_i32,"b":-1_i32,"C":"hashed"},
            doc! {"a":1_i64,"b":-1_i32,"c":"hashed"},
            doc! {"a":1_i32,"b":-1_i32,"c":"HASHED"},
        ] {
            assert_eq!(
                strict_missing(&[doc! {"name":"compound","key":keys.clone()}], &desired),
                drift
            );
            assert_eq!(
                strict_missing(&[doc! {"name":"other","key":keys}], &desired),
                Ok(vec![desired.clone()])
            );
        }
        assert_eq!(
            strict_missing(
                &[doc! {"name":"other","key":{"a":1_i32,"b":-1_i32,"c":"hashed"}}],
                &desired
            ),
            drift
        );
        let empty = doc! {"name":"empty","key":{}};
        assert_eq!(
            strict_missing(std::slice::from_ref(&empty), &empty),
            Ok(vec![])
        );
        for malformed in [
            doc! {"name":"empty"},
            doc! {"name":"empty","key":null},
            doc! {"name":"empty","key":[]},
            doc! {"name":"empty","key":"{}"},
        ] {
            assert_eq!(
                strict_missing(std::slice::from_ref(&malformed), &empty),
                drift
            );
            assert_eq!(
                strict_missing(std::slice::from_ref(&malformed), &malformed),
                drift
            );
        }
    }

    #[test]
    fn strict_index_matches_raw_names_and_checks_global_collation() {
        let nameless = doc! {"key":{"a":1}};
        let null_name = doc! {"name":null,"key":{"a":1}};
        let numeric_name = doc! {"name":5_i32,"key":{"a":1}};
        let drift = Err("Query index key or option drift");
        for desired in [&nameless, &null_name, &numeric_name] {
            assert_eq!(
                strict_missing(std::slice::from_ref(desired), desired),
                Ok(vec![])
            );
        }
        assert_eq!(strict_missing(&[null_name], &nameless), drift);
        assert_eq!(
            strict_missing(&[doc! {"name":5_i64,"key":{"a":1}}], &numeric_name),
            drift
        );
        assert_eq!(strict_missing(&[doc! {}], &nameless), drift);

        let desired = doc! {"name":"candidate","key":{"a":1}};
        let unrelated = [
            doc! {"name":"_ID_","key":{"_id":1},"collation":null},
            doc! {"name":"_id_ ","key":{"_id":1},"collation":false},
            doc! {"name":"_id_","key":{"_id":1}},
            doc! {"name":"_id_","key":{"_id":1},"Collation":null},
        ];
        assert_eq!(
            strict_missing(&unrelated, &desired),
            Ok(vec![desired.clone()])
        );
        assert_eq!(
            strict_missing(&[desired.clone(), desired.clone()], &desired),
            drift
        );
        for collation in [Bson::Null, Bson::Boolean(false), doc! {}.into()] {
            let id = doc! {"name":"_id_","key":null,"collation":collation};
            assert_eq!(
                strict_missing(&[desired.clone(), desired.clone(), id], &desired),
                Err("Query collection has an unreviewed default collation")
            );
        }
    }

    #[test]
    fn strict_index_requires_listed_options_and_only_ignores_v_and_ns_extras() {
        let drift = Err("Query index key or option drift");
        let desired =
            doc! {"name":"indexed","key":{"a":1},"expireAfterSeconds":0_i64,"hidden":false};
        let reordered = doc! {
            "v": null, "ns": null, "hidden": false, "expireAfterSeconds": 0_i64,
            "key": {"a":1}, "name": "indexed",
        };
        assert_eq!(
            strict_missing(std::slice::from_ref(&reordered), &desired),
            Ok(vec![])
        );
        for (field, value) in [
            ("V", Bson::Int32(2)),
            ("NS", Bson::Null),
            ("expireAfterSeconds", Bson::Int32(0)),
            ("hidden", Bson::Boolean(true)),
            ("extra", Bson::Null),
        ] {
            let mut row = reordered.clone();
            row.insert(field, value);
            assert_eq!(strict_missing(&[row], &desired), drift);
        }
        for field in ["v", "ns", "hidden"] {
            let mut row = reordered.clone();
            row.remove(field);
            assert_eq!(strict_missing(&[row], &reordered), drift);
        }

        let without_hidden = doc! {"name":"indexed","key":{"a":1},"expireAfterSeconds":0_i64};
        assert_eq!(
            strict_missing(std::slice::from_ref(&reordered), &without_hidden),
            drift
        );
        for (field, value) in [
            ("v", Bson::Int32(2)),
            ("ns", Bson::String("fixture.records".into())),
        ] {
            let mut row = reordered.clone();
            row.insert(field, value);
            assert_eq!(strict_missing(&[row], &reordered), drift);
        }
    }
}
