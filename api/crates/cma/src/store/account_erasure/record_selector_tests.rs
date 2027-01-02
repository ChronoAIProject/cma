use super::*;
use catalog::InventorySet;
use mongodb::bson::doc;

fn selectors_for(entry: &catalog::Entry, indexed: bool) -> Vec<(&Rule, RecordSelector)> {
    entry
        .rules
        .iter()
        .map(|rule| (rule, selector_for_page(rule, indexed)))
        .collect()
}

#[test]
fn a_foreign_document_with_only_a_recipient_reference_is_redacted() {
    let entry = catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == "cma_document_artifacts")
        .unwrap();
    let mut context = Context::default();
    context.subject = "recipient".to_owned();
    let contexts = [context];
    let row =
        doc! {"_id": "document", "owner_subject": "other", "recipient_subjects": ["recipient"]};
    let selectors = selectors_for(entry, false);
    let delete = SelectorQuery::Delete;
    let matched = first_selector_match(
        delete,
        &observed_selectors(delete, &selectors, entry, &row, &contexts),
    );
    assert_eq!(matched, None);
    assert!(matches!(
        record_route(false, false, false, None),
        RecordRoute::ReadReferences
    ));
    let reference = SelectorQuery::Reference;
    let referenced = first_selector_match(
        reference,
        &observed_selectors(reference, &selectors, entry, &row, &contexts),
    );
    assert_eq!(referenced, Some(0));
    assert!(matches!(
        record_route(false, false, false, Some(true)),
        RecordRoute::Redact
    ));
}

#[test]
fn suggestions_include_the_indexed_author_and_unindexed_agent_without_losing_protection() {
    let entry = catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == "agent_suggestions")
        .unwrap();
    let mut linked = Context::default();
    linked.subject = "linked".to_owned();
    linked
        .sets
        .insert(InventorySet::Agents, BTreeSet::from(["agent".to_owned()]));
    let mut author = Context::default();
    author.subject = "author".to_owned();
    let mut contexts = [author, linked];
    let row = doc! {"_id": "suggestion", "agent_id": "agent", "owner": "author"};
    let selectors = selectors_for(entry, true);
    let query = SelectorQuery::Delete;
    let observed = observed_selectors(query, &selectors, entry, &row, &contexts);
    assert_eq!(first_selector_match(query, &observed), Some(1));
    assert!(matches!(
        record_route(true, false, false, None),
        RecordRoute::CheckDelete
    ));

    contexts[1].protected.insert("agent".to_owned());
    let observed = observed_selectors(query, &selectors, entry, &row, &contexts);
    assert_eq!(first_selector_match(query, &observed), Some(0));
}
