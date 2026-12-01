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

    /// Discover the keys of a registered input family. Values still use
    /// the registered lookup for each selected key.
    pub fn names_with_prefix(
        slot: &'static Setting<SecretSlot>,
        prefix: &'static str,
        recorder: &mut Recorder,
    ) -> impl Iterator<Item = String> + use<> {
        assert!(!prefix.is_empty(), "configuration key prefix is required");
        recorder.note_read(slot.descriptor());
        prefixed_names(std::env::vars_os(), prefix)
    }
}

fn prefixed_names(
    entries: impl Iterator<Item = (OsString, OsString)>,
    prefix: &'static str,
) -> impl Iterator<Item = String> {
    entries.filter_map(move |(name, _)| {
        let name = name.into_string().ok()?;
        name.starts_with(prefix).then_some(name)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn enumerates_only_unicode_keys_in_the_family_regardless_of_value_encoding() {
        let invalid_unicode = OsString::from_vec(vec![255]);
        let invalid_key = OsString::from_vec(b"FIXTURE_PART_\xff".to_vec());
        let entries = [
            ("FIXTURE_PART_2".into(), invalid_unicode),
            (invalid_key, OsString::new()),
            ("UNRELATED".into(), OsString::new()),
            ("FIXTURE_PART_INVALID".into(), OsString::new()),
        ];
        assert_eq!(
            prefixed_names(entries.into_iter(), "FIXTURE_PART_").collect::<Vec<_>>(),
            ["FIXTURE_PART_2", "FIXTURE_PART_INVALID"]
        );
    }
}
