#[path = "reply_targets/authority.rs"]
mod authority;
#[path = "reply_targets/consumers.rs"]
mod consumers;
#[path = "reply_targets/delivery.rs"]
mod delivery;
#[path = "fake_cma.rs"]
pub mod fake_cma;
#[path = "fake_nyxid_reply.rs"]
pub mod fake_nyxid_reply;
#[path = "fake_provider.rs"]
pub mod fake_provider;
#[path = "reply_targets/receipt_contract.rs"]
mod receipt_contract;
#[path = "../../cmaeg-core/tests/routing_policy/fixture.rs"]
pub mod routing_fixture;
#[path = "reply_targets/support.rs"]
mod support;
