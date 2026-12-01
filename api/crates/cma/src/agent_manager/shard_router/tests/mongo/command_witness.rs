use mongodb::bson::{doc, Bson, Document};

/// Extract the filtering predicate from the actual discovery command.
/// An aggregate's ordinary and union arms must scope their first stage.
pub(super) fn discovery_predicates(command: &Document) -> Result<Vec<&Document>, &'static str> {
    if command.contains_key("find") {
        return Ok(vec![command
            .get_document("filter")
            .map_err(|_| "find is missing its filter")?]);
    }
    if command.contains_key("count") || command.contains_key("distinct") {
        return Ok(vec![command
            .get_document("query")
            .map_err(|_| "count or distinct is missing its query")?]);
    }
    if !command.contains_key("aggregate") {
        return Err("expected a find or aggregate discovery command");
    }
    let pipeline = command
        .get_array("pipeline")
        .map_err(|_| "aggregate is missing its pipeline")?;
    let mut predicates = Vec::new();
    collect_pipeline_predicates(pipeline, &mut predicates)?;
    Ok(predicates)
}

fn collect_pipeline_predicates<'a>(
    pipeline: &'a [Bson],
    predicates: &mut Vec<&'a Document>,
) -> Result<(), &'static str> {
    let first = pipeline
        .first()
        .and_then(Bson::as_document)
        .and_then(|stage| stage.get_document("$match").ok())
        .ok_or("every discovery arm must begin with a match")?;
    predicates.push(first);
    for stage in pipeline.iter().skip(1).filter_map(Bson::as_document) {
        if let Some(union) = stage.get("$unionWith") {
            let pipeline = union
                .as_document()
                .and_then(|union| union.get_array("pipeline").ok())
                .ok_or("discovery union is missing its scoped pipeline")?;
            collect_pipeline_predicates(pipeline, predicates)?;
        }
    }
    Ok(())
}

/// Recognize a required exact integer bucket slice at the root or under a conjunction.
pub(super) fn requires_shard_scope(predicate: &Document, buckets: &[u16]) -> bool {
    let has_shard_scope = predicate
        .get_document("shard_id")
        .and_then(|shard| shard.get_array("$in"))
        .is_ok_and(|values| {
            let actual = values.iter().map(|value| match value {
                Bson::Int32(value) => u16::try_from(*value).ok(),
                Bson::Int64(value) => u16::try_from(*value).ok(),
                _ => None,
            });
            actual.eq(buckets.iter().copied().map(Some))
        });
    has_shard_scope
        || predicate.get_array("$and").is_ok_and(|conjuncts| {
            conjuncts
                .iter()
                .filter_map(Bson::as_document)
                .any(|clause| requires_shard_scope(clause, buckets))
        })
}

/// Run the driver's actual observed query shape through explain outside its original session.
pub(super) fn execution_stats_command(mut observed: Document) -> Document {
    for wire_field in [
        "$db",
        "$clusterTime",
        "$readPreference",
        "lsid",
        "txnNumber",
        "autocommit",
        "startTransaction",
        "readConcern",
        "writeConcern",
    ] {
        observed.remove(wire_field);
    }
    doc! {"explain": observed, "verbosity": "executionStats"}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_requires_integer_bucket_scope_in_a_required_clause() {
        let valid = doc! {"$and": [
            {"status": "pending"},
            {"shard_id": {"$in": [10_i64, 21_i64]}},
            {"due_at": {"$lte": 23_i64}},
        ]};
        let command = doc! {"find": "sandbox", "filter": &valid, "limit": 1};
        assert_eq!(discovery_predicates(&command).unwrap(), vec![&valid]);
        assert!(requires_shard_scope(&valid, &[10, 21]));
        assert!(!requires_shard_scope(&valid, &[10]));
        assert!(!requires_shard_scope(
            &doc! {"shard_id": {"$in": [10.0, 21.0]}},
            &[10, 21]
        ));
        assert!(!requires_shard_scope(
            &doc! {"$or": [&valid, {"status": "pending"}]},
            &[10, 21]
        ));
    }

    #[test]
    fn aggregate_rejects_unscoped_union_or_match_after_limit() {
        let valid = doc! {"$match": {"shard_id": {"$in": [10_i32]}}};
        let command = doc! {"aggregate": "agents", "pipeline": [
            &valid,
            {"$unionWith": {"coll": "agents", "pipeline": [
                &valid,
                {"$sort": {"ready_at": 1}},
            ]}},
            {"$limit": 1},
        ]};
        let predicates = discovery_predicates(&command).unwrap();
        assert_eq!(predicates.len(), 2);
        assert!(predicates.iter().all(|p| requires_shard_scope(p, &[10])));

        let bad_arm = doc! {"aggregate": "agents", "pipeline": [
            &valid,
            {"$unionWith": {"coll": "agents", "pipeline": [
                {"$limit": 1},
                &valid,
            ]}},
        ]};
        assert!(discovery_predicates(&bad_arm).is_err());

        let wrong_scope = doc! {"aggregate": "agents", "pipeline": [
            &valid,
            {"$unionWith": {"coll": "agents", "pipeline": [
                {"$match": {"status": "pending"}},
            ]}},
        ]};
        assert!(discovery_predicates(&wrong_scope)
            .unwrap()
            .iter()
            .any(|p| !requires_shard_scope(p, &[10])));
    }

    #[test]
    fn explain_retains_predicate_sort_and_limit_without_session_fields() {
        let logical_query = doc! {
            "find": "workspaces",
            "filter": {"shard_id": {"$in": [10_i32]}},
            "sort": {"due_at": 1, "_id": 1},
            "limit": 1,
        };
        let mut observed = logical_query.clone();
        observed
            .extend(doc! {"lsid": {}, "$db": "fixture", "txnNumber": 2_i64, "autocommit": false});
        assert_eq!(
            execution_stats_command(observed),
            doc! {"explain": logical_query, "verbosity": "executionStats"}
        );
    }
}
