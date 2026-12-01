use super::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::store::{SandboxLaunchCommandStore, SandboxLifecycleCommandStore};

fn require_command_stores<T: SandboxLifecycleCommandStore + SandboxLaunchCommandStore>() {}

const _: fn() = require_command_stores::<MongoSandboxStore>;
