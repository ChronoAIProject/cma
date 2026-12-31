//! Resource targets use raw IDs, sandbox:<ID>, and concrete HTTP path segments.
//! MatchedPath templates and account/platform audits contain no source identity.
use super::{
    activity_rules::{activity_probe, activity_selection, ActivityProbe, ActivitySelection},
    Result, REFUSED,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

// formal: core — Refuse a resource path with encoded segments before reading activity ownership. | MongoDB | Observe whether the same-session probe returned a row and encode the selected query. | activity_rules::archive_activity_probe_rule | activity_rules::archive_activity_selection_rule
pub async fn selection(
    db: &Database,
    resources: &[String],
    sandboxes: &[String],
    session: &mut ClientSession,
) -> Result<Document> {
    // URI encoding can conceal a source ID from a literal segment comparison.
    // No canonicalization of ambiguous retained inputs is invented during export.
    let probe = activity_probe();
    let encoded_path_found = db
        .collection::<Document>(probe.collection)
        .find_one(doc! {
            probe.kind_field: probe.kind, probe.target_field: {"$regex": probe.encoded_path}
        })
        .projection(doc! {"_id":1})
        .max_time(std::time::Duration::from_secs(probe.timeout_seconds))
        .session(session)
        .await
        .map_err(|_| REFUSED)?
        .is_some();
    let plan = activity_selection(encoded_path_found, resources, sandboxes).ok_or(REFUSED)?;
    Ok(encode_selection(&probe, plan))
}

// formal: core — Encode the two original activity ownership query arms. | BSON | Use the exact Mongo operators for raw target membership and path segment intersection. | activity_rules::archive_activity_selection_rule
fn encode_selection(probe: &ActivityProbe, plan: ActivitySelection<'_, String>) -> Document {
    let mut targets = plan.resources.to_vec();
    targets.extend(
        plan.sandboxes
            .iter()
            .map(|id| format!("{}{id}", plan.sandbox_prefix)),
    );
    doc! {probe.kind_field: probe.kind, "$or": [
        {probe.target_field: {"$in": targets}},
        {probe.target_field: {"$regex": plan.api_path}, "$expr": {"$gt": [
            {"$size": {"$setIntersection": [
                {"$split": [{"$ifNull": [plan.target_expression, plan.empty_target]}, plan.segment_separator]},
                plan.resources
            ]}}, plan.matches_greater_than
        ]}}
    ]}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_filter_keeps_raw_targets_and_complete_api_path_segments() {
        let resources = ["a1".to_owned(), "a2".to_owned()];
        let sandboxes = ["s1".to_owned()];
        assert!(activity_selection(true, &resources, &sandboxes).is_none());
        let plan = activity_selection(false, &resources, &sandboxes).unwrap();
        assert_eq!(
            encode_selection(&activity_probe(), plan),
            doc! {"record.target.kind":"resource", "$or":[
                {"record.target.id":{"$in":["a1","a2","sandbox:s1"]}},
                {"record.target.id":{"$regex":"^/api/v1/"},"$expr":{"$gt":[
                    {"$size":{"$setIntersection":[
                        {"$split":[{"$ifNull":["$record.target.id",""]},"/"]},
                        ["a1","a2"]
                    ]}},0
                ]}}
            ]}
        );
    }
}
