#[path = "delivery/boundaries.rs"]
mod boundaries;
#[path = "delivery/commonmark.rs"]
mod commonmark;
#[path = "delivery/commonmark_interactive.rs"]
mod commonmark_interactive;
#[path = "delivery/complete.rs"]
mod complete;
#[path = "delivery/complete_budget.rs"]
mod complete_budget;
#[path = "delivery/consumer_isolation.rs"]
mod consumer_isolation;
#[path = "delivery/consumer_refs.rs"]
mod consumer_refs;
#[path = "delivery/engine.rs"]
mod engine;
#[path = "fake_cma.rs"]
pub mod fake_cma;
#[path = "delivery/fake_http.rs"]
pub mod fake_http;
#[path = "fake_nyxid_reply.rs"]
pub mod fake_nyxid_reply;
#[path = "fake_provider.rs"]
pub mod fake_provider;
#[path = "delivery/integration.rs"]
mod integration;
#[path = "delivery/lark_cards.rs"]
mod lark_cards;
#[path = "delivery/multi_relay_cards.rs"]
mod multi_relay_cards;
#[path = "delivery/native_media.rs"]
mod native_media;
#[path = "delivery/observations.rs"]
mod observations;
#[path = "delivery/platforms.rs"]
mod platforms;
#[path = "delivery/produced.rs"]
mod produced;
#[path = "delivery/recording.rs"]
mod recording;
#[path = "delivery/recording_fixtures.rs"]
pub mod recording_fixtures;
#[path = "delivery/recording_interactive.rs"]
mod recording_interactive;
#[path = "delivery/recording_support.rs"]
pub mod recording_support;
#[path = "relay/support.rs"]
pub mod relay_support;
#[path = "delivery/relay_transport.rs"]
mod relay_transport;
#[path = "support/routed_harness.rs"]
#[allow(dead_code)]
mod routed_harness;
#[path = "relay/signer.rs"]
pub mod signer;
#[path = "delivery/support.rs"]
mod support;
#[path = "delivery/transport.rs"]
mod transport;
#[path = "delivery/whatsapp_interactions.rs"]
mod whatsapp_interactions;

#[path = "delivery/relay_edits.rs"]
mod relay_edits;
