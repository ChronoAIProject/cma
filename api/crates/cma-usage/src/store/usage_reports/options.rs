//! BSON plans for the bounded report option lookup.

use crate::{
    report_options_rules::{
        options_page_size, options_range, options_read, options_regex_escape, DiscoveryKind,
        OptionsRange, OptionsRead, OwnerOptionsSource,
    },
    sandbox_metrics::{OptionKind, OptionQuery, OwnerContextAccess},
};
use mongodb::bson::{doc, Document};

// formal: core — Emit the chosen source, range and lookahead in BSON. | crate::report_options_rules::options_read
pub fn option_pipeline(
    query: &OptionQuery,
    after: Option<&str>,
    limit: u16,
    owner_context: OwnerContextAccess,
    users: &'static str,
    states: &'static str,
) -> (&'static str, Vec<Document>) {
    let page_size = i64::from(options_page_size(limit));
    let range = options_range(query.selected.as_deref(), after);
    let kind = match query.kind {
        OptionKind::Owner => DiscoveryKind::Owner,
        OptionKind::Sandbox => DiscoveryKind::Sandbox,
        OptionKind::Runtime => DiscoveryKind::Runtime,
    };
    match options_read(
        kind,
        matches!(owner_context, OwnerContextAccess::DirectoryRead),
        query.owner.as_deref(),
        &query.search,
    ) {
        OptionsRead::Owner(source) => {
            owner_pipeline(range, &query.search, page_size, source, users, states)
        }
        OptionsRead::Sandbox { owner, search } => {
            let mut filter = option_range("_id", &range);
            if let Some(owner) = owner {
                filter.insert("owner", owner);
            }
            let mut pipeline = vec![
                doc! {"$match":filter},
                doc! {"$project":{"name":"$record.name","owner":1,"created_at":"$record.created_at"}},
            ];
            append_page(&mut pipeline, search, page_size);
            // Join owner display context only after reducing to the bounded page.
            pipeline.extend([
                doc! {"$lookup":{"from":users,"localField":"owner","foreignField":"_id","as":"identity"}},
                doc! {"$project":{"name":1,"owner":1,"created_at":1,"owner_name":{"$arrayElemAt":["$identity.display_name",0]}}},
            ]);
            (states, pipeline)
        }
        OptionsRead::Runtime { search } => {
            let mut pipeline = vec![
                doc! {"$project":{"version":{"$ifNull":["$record.runtime.runtime_version","$record.lifecycle.suspended_runtime.runtime_version"]}}},
                doc! {"$match":{"version":{"$type":"string","$ne":""}}},
                doc! {"$group":{"_id":"$version"}},
                doc! {"$set":{"name":"$_id"}},
            ];
            if !matches!(range, OptionsRange::All) {
                pipeline.push(doc! {"$match":option_range("_id", &range)});
            }
            append_page(&mut pipeline, search, page_size);
            ("sandboxes", pipeline)
        }
    }
}

// formal: core — BSON carries the proved search and page inputs. | crate::report_options_rules::options_read
fn append_page(pipeline: &mut Vec<Document>, search: Option<&str>, page_size: i64) {
    if let Some(search) = search {
        pipeline.push(doc! {"$match":{"name":name_search(search)}});
    }
    pipeline.extend([doc! {"$sort":{"_id":1}}, doc! {"$limit":page_size}]);
}

// formal: core — Encode the exact selected and exclusive cursor range in the given plan.
fn option_range(field: &str, range: &OptionsRange<'_>) -> Document {
    match *range {
        OptionsRange::Selected(value) => doc! {(field):value},
        OptionsRange::After(after) => doc! {(field):{"$gt":after}},
        OptionsRange::All => Document::new(),
    }
}

// formal: core — BSON encodes the pattern; options_regex_escape chooses the escaped characters. | crate::report_options_rules::options_regex_escape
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

// formal: core — BSON encodes the returned owner source and the matching membership steps. | crate::report_options_rules::owner_options_source
fn owner_pipeline(
    range: OptionsRange<'_>,
    search_text: &str,
    page_size: i64,
    source: OwnerOptionsSource,
    users_collection: &'static str,
    states: &'static str,
) -> (&'static str, Vec<Document>) {
    let search = matches!(
        source,
        OwnerOptionsSource::DirectorySearch | OwnerOptionsSource::RetainedSearch
    );
    let mut users = option_range("_id", &range);
    if search {
        users.insert("display_name", name_search(search_text));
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
        doc! {"$match":option_range("owner", &range)},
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
