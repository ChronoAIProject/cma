#[path = "custom/attachments.rs"]
mod attachments;
#[path = "custom/cold_binding.rs"]
mod cold_binding;
#[path = "fake_cma.rs"]
#[allow(dead_code)]
mod fake_cma;
#[path = "fake_provider.rs"]
pub mod fake_provider;
#[path = "custom/ingress.rs"]
mod ingress;
#[path = "custom/partition_keys.rs"]
mod partition_keys;
#[path = "custom/receiver.rs"]
mod receiver;
#[path = "relay/support.rs"]
pub mod relay_support;
#[path = "custom/replay.rs"]
mod replay;
#[path = "support/routed_harness.rs"]
#[allow(dead_code)]
mod routed_harness;
#[path = "relay/signer.rs"]
pub mod signer;
#[path = "custom/sinks.rs"]
mod sinks;
#[path = "custom/support.rs"]
mod support;

#[path = "custom/context_retry.rs"]
mod context_retry;
