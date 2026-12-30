use super::super::{directory::USERS, sandbox_usage::STATES};
use super::*;
use futures_util::TryStreamExt;
use layer2_core::sandbox_metrics::{
    cursor::Cursor, disambiguate_options_with_context, option_label, FilterOption, FilterOptions,
    OptionContext, OptionKind, OptionQuery, Order, OwnerContextAccess, Scope, Sort,
};

const DOMAIN: &str = "usage-options-v1";
impl ReportingStore {
    pub(super) async fn read_options(
        &self,
        scope: &Scope,
        query: OptionQuery,
        owner_context: OwnerContextAccess,
    ) -> Result<FilterOptions> {
        if !scope.admin {
            return Err(MetricsError::Forbidden);
        }
        let limit = query.validate()?;
        let hash = query.cursor_key()?;
        let after = query
            .cursor
            .as_deref()
            .map(|token| {
                self.signer
                    .decode(token, scope, DOMAIN, &hash, Sort::Name, Order::Asc)
            })
            .transpose()?;
        let after = after
            .as_ref()
            .map(|cursor| {
                cursor
                    .last_value
                    .as_str()
                    .ok_or_else(|| MetricsError::Invalid("Invalid option cursor.".into()))
            })
            .transpose()?;
        let _timer = self.time_read("filter_options")?;
        let (collection, pipeline) = option_pipeline(&query, after, limit, owner_context);
        // Discovery does not submit, poll, or require a report, and does not use
        // report admission. Only a bounded public projection leaves the store.
        // Driver errors can contain query text; never log them or display names.
        let mut cursor = self
            .collection(collection)
            .aggregate(pipeline)
            .max_time(DB_DEADLINE)
            .batch_size(u32::from(limit) + 1)
            .await
            .map_err(|_| MetricsError::Unavailable)?;
        let mut items = Vec::new();
        let mut hints = Vec::new();
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| MetricsError::Unavailable)?
        {
            let value = row.get_str("_id").map_err(|_| MetricsError::Unavailable)?;
            hints.push(match query.kind {
                OptionKind::Owner => OptionContext::owner_with_access(
                    row.get_str("first_seen_at").ok(),
                    owner_context,
                ),
                OptionKind::Sandbox => OptionContext::sandbox(
                    row.get_str("owner").unwrap_or(""),
                    row.get_str("owner_name").ok(),
                    row.get_i64("created_at")
                        .ok()
                        .and_then(|at| u64::try_from(at).ok()),
                ),
                OptionKind::Runtime => OptionContext::default(),
            });
            items.push(FilterOption {
                value: value.into(),
                label: option_label(query.kind, value, row.get_str("name").ok()),
                disambiguator: None,
            });
        }
        let next = if items.len() > usize::from(limit) {
            items.pop();
            Some(
                self.signer.encode(&Cursor {
                    principal: scope.principal.clone(),
                    admin: true,
                    filter_hash: hash,
                    report_id: DOMAIN.into(),
                    sort: Sort::Name,
                    order: Order::Asc,
                    last_value: items
                        .last()
                        .ok_or(MetricsError::Unavailable)?
                        .value
                        .clone()
                        .into(),
                    last_null: false,
                    sandbox_id: String::new(),
                })?,
            )
        } else {
            None
        };
        disambiguate_options_with_context(&mut items, &hints);
        Ok(FilterOptions { items, next })
    }
}

fn option_pipeline(
    query: &OptionQuery,
    after: Option<&str>,
    limit: u16,
    owner_context: OwnerContextAccess,
) -> (&'static str, Vec<Document>) {
    let mut pipeline = Vec::new();
    let collection = if query.kind == OptionKind::Runtime {
        "sandboxes"
    } else {
        STATES
    };
    match query.kind {
        OptionKind::Owner => {
            return owner_pipeline(query, after, i64::from(limit) + 1, owner_context);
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
    if !query.search.trim().is_empty() {
        pipeline.push(doc! {"$match":{"name":name_search(&query.search)}});
    }
    pipeline.extend([doc! {"$sort":{"_id":1}}, doc! {"$limit":i64::from(limit)+1}]);
    if query.kind == OptionKind::Sandbox {
        // Join owner display context only after reducing to the bounded page.
        pipeline.extend([
            doc! {"$lookup":{"from":USERS,"localField":"owner","foreignField":"_id","as":"identity"}},
            doc! {"$project":{"name":1,"owner":1,"created_at":1,"owner_name":{"$arrayElemAt":["$identity.display_name",0]}}},
        ]);
    }
    (collection, pipeline)
}

fn option_range(field: &str, query: &OptionQuery, after: Option<&str>) -> Document {
    let mut filter = Document::new();
    if let Some(value) = &query.selected {
        filter.insert(field, value);
    } else if let Some(after) = after {
        filter.insert(field, doc! {"$gt":after});
    }
    filter
}

fn name_search(search: &str) -> Document {
    let mut escaped = String::with_capacity(search.len());
    for c in search.trim().chars() {
        if ".+*?()|[]{}^$\\".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    doc! {"$regex":escaped,"$options":"i"}
}

fn owner_pipeline(
    query: &OptionQuery,
    after: Option<&str>,
    page_size: i64,
    access: OwnerContextAccess,
) -> (&'static str, Vec<Document>) {
    let directory = matches!(access, OwnerContextAccess::DirectoryRead);
    let search = !query.search.trim().is_empty();
    let mut users = option_range("_id", query, after);
    if search {
        users.insert("display_name", name_search(&query.search));
    }
    let mut pipeline = vec![doc! {"$match":users}, doc! {"$sort":{"_id":1}}];
    if search && !directory {
        // A matching name alone cannot make a directory member visible.
        pipeline.extend([
            doc! {"$lookup":{"from":STATES,"localField":"_id","foreignField":"owner",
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
        return (USERS, pipeline);
    }

    let mut owners = vec![
        doc! {"$match":option_range("owner", query, after)},
        doc! {"$group":{"_id":"$owner"}},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":page_size},
    ];
    if !directory {
        owners.extend([
            doc! {"$lookup":{"from":USERS,"localField":"_id","foreignField":"_id","as":"identity"}},
            doc! {"$project":{"name":{"$arrayElemAt":["$identity.display_name",0]},"first_seen_at":{"$arrayElemAt":["$identity.first_seen_at",0]}}},
        ]);
        return (STATES, owners);
    }

    // Both sources use the same exclusive ID bound. The first page of distinct
    // IDs from each covers the merged page, including its lookahead row.
    pipeline.extend([
        doc! {"$unionWith":{"coll":STATES,"pipeline":owners}},
        doc! {"$group":{"_id":"$_id","name":{"$max":"$name"},"first_seen_at":{"$max":"$first_seen_at"}}},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":page_size},
    ]);
    (USERS, pipeline)
}

#[cfg(test)]
mod tests {
    #[test]
    fn owner_options_pipeline_keeps_live_directory_authority() {
        use super::*;

        let mut query = OptionQuery {
            kind: OptionKind::Owner,
            search: "  Taylor.(QA)  ".into(),
            owner: None,
            selected: Some("owner-a".into()),
            cursor: None,
            limit: Some(3),
        };
        let (collection, restricted) =
            option_pipeline(&query, Some("owner-f"), 3, OwnerContextAccess::DateOnly);
        assert_eq!(collection, "users");
        assert_eq!(restricted.len(), 6);
        assert_eq!(
            restricted[0],
            doc! {"$match":{"_id":"owner-a","display_name":{"$regex":r"Taylor\.\(QA\)","$options":"i"}}}
        );
        assert_eq!(
            restricted[2],
            doc! {"$lookup":{"from":"sandbox_usage","localField":"_id","foreignField":"owner",
            "pipeline":[{"$limit":1},{"$project":{"_id":1}}],"as":"owned"}}
        );
        assert_eq!(restricted[3], doc! {"$match":{"owned.0":{"$exists":true}}});
        let (collection, directory) = option_pipeline(
            &query,
            Some("owner-f"),
            3,
            OwnerContextAccess::DirectoryRead,
        );
        assert_eq!(collection, "users");
        assert_eq!(
            directory,
            vec![
                restricted[0].clone(),
                doc! {"$sort":{"_id":1}},
                doc! {"$limit":4_i64},
                doc! {"$project":{"name":"$display_name","first_seen_at":1}},
            ]
        );

        query.selected = None;
        query.search = " \u{2003}".into();
        let (collection, retained_ids) =
            option_pipeline(&query, Some("owner-f"), 3, OwnerContextAccess::DateOnly);
        assert_eq!(collection, "sandbox_usage");
        assert_eq!(retained_ids.len(), 6);
        assert_eq!(retained_ids[0], doc! {"$match":{"owner":{"$gt":"owner-f"}}});
        assert_eq!(retained_ids[3], doc! {"$limit":4_i64});
        assert_eq!(
            retained_ids[4],
            doc! {"$lookup":{"from":"users","localField":"_id","foreignField":"_id","as":"identity"}}
        );

        let (collection, merged) = option_pipeline(
            &query,
            Some("owner-f"),
            3,
            OwnerContextAccess::DirectoryRead,
        );
        assert_eq!(collection, "users");
        assert_eq!(merged.len(), 8);
        assert_eq!(merged[0], doc! {"$match":{"_id":{"$gt":"owner-f"}}});
        assert_eq!(
            merged[4],
            doc! {"$unionWith":{"coll":"sandbox_usage","pipeline":retained_ids[..4].to_vec()}}
        );
        assert_eq!(merged[7], doc! {"$limit":4_i64});
    }
}
