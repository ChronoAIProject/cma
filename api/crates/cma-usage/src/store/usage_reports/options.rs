//! BSON plans for the bounded report option lookup.

use crate::{
    report_options_rules::{
        options_page_size, options_range, options_regex_escape, owner_options_source, OptionsRange,
        OwnerOptionsSource,
    },
    report_validation::blank_text,
    sandbox_metrics::{OptionKind, OptionQuery, OwnerContextAccess},
};
use mongodb::bson::{doc, Document};

// formal: core — Emit the chosen source, range and lookahead in BSON. | report_options::owner_options_pipeline_keeps_live_directory_authority
pub fn option_pipeline(
    query: &OptionQuery,
    after: Option<&str>,
    limit: u16,
    owner_context: OwnerContextAccess,
    users: &'static str,
    states: &'static str,
) -> (&'static str, Vec<Document>) {
    let mut pipeline = Vec::new();
    let page_size = i64::from(options_page_size(limit));
    let collection = if query.kind == OptionKind::Runtime {
        "sandboxes"
    } else {
        states
    };
    match query.kind {
        OptionKind::Owner => {
            return owner_pipeline(query, after, page_size, owner_context, users, states);
        }
        OptionKind::Sandbox => {
            let mut filter = option_range("_id", query, after);
            if let Some(owner) = &query.owner {
                filter.insert("owner", owner);
            }
            pipeline.extend([
                doc! {"$match":filter},
                doc! {"$project":{"name":"$record.name","owner":1,"created_at":"$record.created_at"}},
            ]);
        }
        OptionKind::Runtime => {
            pipeline.extend([
                doc! {"$project":{"version":{"$ifNull":["$record.runtime.runtime_version","$record.lifecycle.suspended_runtime.runtime_version"]}}},
                doc! {"$match":{"version":{"$type":"string","$ne":""}}},
                doc! {"$group":{"_id":"$version"}},
                doc! {"$set":{"name":"$_id"}},
            ]);
            if query.selected.is_some() || after.is_some() {
                pipeline.push(doc! {"$match":option_range("_id", query, after)});
            }
        }
    }
    if !blank_text(&query.search) {
        pipeline.push(doc! {"$match":{"name":name_search(&query.search)}});
    }
    pipeline.extend([doc! {"$sort":{"_id":1}}, doc! {"$limit":page_size}]);
    if query.kind == OptionKind::Sandbox {
        // Join owner display context only after reducing to the bounded page.
        pipeline.extend([
            doc! {"$lookup":{"from":users,"localField":"owner","foreignField":"_id","as":"identity"}},
            doc! {"$project":{"name":1,"owner":1,"created_at":1,"owner_name":{"$arrayElemAt":["$identity.display_name",0]}}},
        ]);
    }
    (collection, pipeline)
}

// formal: core — Encode exact selected and exclusive cursor range as BSON. | report_options::owner_options_pipeline_keeps_live_directory_authority
fn option_range(field: &str, query: &OptionQuery, after: Option<&str>) -> Document {
    match options_range(query.selected.as_deref(), after) {
        OptionsRange::Selected(value) => doc! {(field):value},
        OptionsRange::After(after) => doc! {(field):{"$gt":after}},
        OptionsRange::All => Document::new(),
    }
}

// formal: core — String trimming and BSON encode the pattern; options_regex_escape picks characters. | report_options::owner_options_pipeline_keeps_live_directory_authority
fn name_search(search: &str) -> Document {
    let mut escaped = String::with_capacity(search.len());
    for c in search.trim().chars() {
        if options_regex_escape(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    doc! {"$regex":escaped,"$options":"i"}
}

// formal: core — Encode ownership and directory limits using owner_options_source. | report_options::owner_options_pipeline_keeps_live_directory_authority
fn owner_pipeline(
    query: &OptionQuery,
    after: Option<&str>,
    page_size: i64,
    access: OwnerContextAccess,
    users_collection: &'static str,
    states: &'static str,
) -> (&'static str, Vec<Document>) {
    let directory = matches!(access, OwnerContextAccess::DirectoryRead);
    let source = owner_options_source(directory, &query.search);
    let search = matches!(
        source,
        OwnerOptionsSource::DirectorySearch | OwnerOptionsSource::RetainedSearch
    );
    let mut users = option_range("_id", query, after);
    if search {
        users.insert("display_name", name_search(&query.search));
    }
    let mut pipeline = vec![doc! {"$match":users}, doc! {"$sort":{"_id":1}}];
    if matches!(source, OwnerOptionsSource::RetainedSearch) {
        // A matching name alone cannot make a directory member visible.
        pipeline.extend([
            doc! {"$lookup":{"from":states,"localField":"_id","foreignField":"owner",
            "pipeline":[{"$limit":1},{"$project":{"_id":1}}],"as":"owned"}},
            doc! {"$match":{"owned.0":{"$exists":true}}},
        ]);
    }
    pipeline.extend([
        doc! {"$limit":page_size},
        doc! {"$project":{"name":"$display_name","first_seen_at":1}},
    ]);
    // All searchable names come from the directory, even for retained owners.
    if search {
        return (users_collection, pipeline);
    }

    let mut owners = vec![
        doc! {"$match":option_range("owner", query, after)},
        doc! {"$group":{"_id":"$owner"}},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":page_size},
    ];
    if matches!(source, OwnerOptionsSource::RetainedIds) {
        owners.extend([
            doc! {"$lookup":{"from":users_collection,"localField":"_id","foreignField":"_id","as":"identity"}},
            doc! {"$project":{"name":{"$arrayElemAt":["$identity.display_name",0]},"first_seen_at":{"$arrayElemAt":["$identity.first_seen_at",0]}}},
        ]);
        return (states, owners);
    }

    // Both sources use the same exclusive ID bound. The first page of distinct
    // IDs from each covers the merged page, including its lookahead row.
    pipeline.extend([
        doc! {"$unionWith":{"coll":states,"pipeline":owners}},
        doc! {"$group":{"_id":"$_id","name":{"$max":"$name"},"first_seen_at":{"$max":"$first_seen_at"}}},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":page_size},
    ]);
    (users_collection, pipeline)
}
