//! Channel page data assembled after the host checks owner authority.

use std::sync::Arc;

use cmaeg_core::ids::{ChannelId, RecordId};
use time::OffsetDateTime;

use super::summary::ChannelSummary;

/// A channel's recent traffic, as the channel list shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecentActivity {
    /// When the newest entry the ring holds was recorded.
    pub last_event: Option<OffsetDateTime>,
    /// Entries recorded since the cut-off.
    pub events: usize,
    /// Of those, the ones that failed.
    pub failures: usize,
}

/// One page of the owner's channels, as the layout shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelPage {
    pub rows: Vec<ChannelRow>,
    /// Channels the owner has in all, across pages.
    pub total: usize,
    /// While the index is still loading: how many records it has seen.
    pub loading: Option<u64>,
    /// True when the index stopped at its bound and the list may be short.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    pub record_id: String,
    /// Empty until the channel's summary has been read.
    pub name: String,
    /// The version the owner index holds.
    pub version: u64,
    /// The summary memory holds for that version, if any.
    pub summary: Option<Arc<ChannelSummary>>,
    /// The last hour of the channel's activity ring.
    pub activity: RecentActivity,
}

/// One channel `auth` owns, as its detail pages show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelView {
    pub record: RecordId,
    /// The version the owner index holds.
    pub version: u64,
    pub summary: Arc<ChannelSummary>,
    /// The channel id to display, when one was seen.
    pub channel_id: Option<ChannelId>,
}

/// Channels on one page of the console's list.
pub const PAGE_ROWS: usize = 50;
