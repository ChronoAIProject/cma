use crate::{Recorder, SecretSlot, Setting};
use std::{env::VarError, ffi::OsString};

/// Delegate each original read, without caching, normalizing or resolving it.
pub struct RegisteredLookup<R> {
    read: R,
}

impl<R> RegisteredLookup<R> {
    // formal: no decision — Store the supplied reader for later use.
    pub const fn new(read: R) -> Self {
        Self { read }
    }

    // formal: core — Record the descriptor's read before forwarding its exact name and returning the reader's original result. | observation_rules::entry_refusal
    pub fn read<T, V>(&mut self, setting: &'static Setting<T>, recorder: &mut Recorder) -> V
    where
        R: FnMut(&str) -> V,
    {
        recorder.note_read(setting.descriptor());
        (self.read)(setting.descriptor().name())
    }

    // formal: core — Record the slot before forwarding the original private name only to the reader. | observation_rules::entry_refusal
    pub fn dynamic_secret<V>(
        &mut self,
        slot: &'static Setting<SecretSlot>,
        private_name: &str,
        recorder: &mut Recorder,
    ) -> V
    where
        R: FnMut(&str) -> V,
    {
        recorder.note_read(slot.descriptor());
        (self.read)(private_name)
    }
}

pub struct ProcessEnv;

impl ProcessEnv {
    // formal: blocked — Wrap the Unicode environment reader. | std::env::var | Process-environment access occurs in the reader closure. The wrapper forwards the original name. | observation::lookup_forwards_every_exact_name_result_and_read_observation
    pub fn unicode() -> RegisteredLookup<impl FnMut(&str) -> Result<String, VarError>> {
        RegisteredLookup::new(|name: &str| std::env::var(name))
    }

    // formal: blocked — Wrap the native environment reader. | std::env::var_os | Process-environment access occurs in the reader closure. The wrapper forwards the original name. | observation::lookup_forwards_every_exact_name_result_and_read_observation
    pub fn native() -> RegisteredLookup<impl FnMut(&str) -> Option<OsString>> {
        RegisteredLookup::new(|name: &str| std::env::var_os(name))
    }
}
