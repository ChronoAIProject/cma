use crate::{Recorder, SecretSlot, Setting};
use std::{env::VarError, ffi::OsString};

/// Delegate each original read, without caching, normalizing or resolving it.
pub struct RegisteredLookup<R> {
    read: R,
}

impl<R> RegisteredLookup<R> {
    pub const fn new(read: R) -> Self {
        Self { read }
    }

    pub fn read<T, V>(&mut self, setting: &'static Setting<T>, recorder: &mut Recorder) -> V
    where
        R: FnMut(&str) -> V,
    {
        recorder.note_read(setting.descriptor());
        (self.read)(setting.descriptor().name())
    }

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
    pub fn unicode() -> RegisteredLookup<impl FnMut(&str) -> Result<String, VarError>> {
        RegisteredLookup::new(|name: &str| std::env::var(name))
    }

    pub fn native() -> RegisteredLookup<impl FnMut(&str) -> Option<OsString>> {
        RegisteredLookup::new(|name: &str| std::env::var_os(name))
    }
}
