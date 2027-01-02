use super::options::option_pipeline;
use super::*;
use crate::report_options_rules::{options_access, options_cursor, options_page_size};
use crate::sandbox_metrics::{
    cursor::Cursor, disambiguate_options_with_context, option_label, FilterOption, FilterOptions,
    OptionContext, OptionKind, OptionQuery, Order, OwnerContextAccess, Scope, Sort,
};
use crate::{pool::DB_DEADLINE, ReportingStore};
use futures_util::TryStreamExt;

const DOMAIN: &str = "usage-options-v1";
impl ReportingStore {
    // formal: core — MongoDB async reads and the application timer follow the proved admin, range and cursor rules. | crate::report_options_rules::options_access
    pub async fn read_options<T>(
        &self,
        scope: &Scope,
        query: OptionQuery,
        owner_context: OwnerContextAccess,
        users: &'static str,
        time_read: impl FnOnce() -> Result<T>,
    ) -> Result<FilterOptions> {
        options_access(scope.admin)?;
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
        let _timer = time_read()?;
        let (collection, pipeline) = option_pipeline(
            &query,
            after,
            limit,
            owner_context,
            users,
            ALLOCATION_STATES,
        );
        // Discovery does not submit, poll, or require a report, and does not use
        // report admission. Only a bounded public projection leaves the store.
        // Driver errors can contain query text; never log them or display names.
        let mut cursor = self
            .collection(collection)
            .aggregate(pipeline)
            .max_time(DB_DEADLINE)
            .batch_size(options_page_size(limit))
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
        let next = if let Some(last) = options_cursor(items.len(), limit)? {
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
                        .get(last)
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
