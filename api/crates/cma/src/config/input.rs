//! Typed inputs for Agent Manager startup configuration.

use std::env::VarError;

use cma_effective_config::{Origin, Recorder, RegisteredLookup, Setting};

use super::bundle::standalone_origin;

pub(super) type LookupResult = Result<Option<String>, String>;

pub(super) fn unicode(name: &str, result: Result<String, VarError>) -> LookupResult {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => Err(format!("{name} is not valid Unicode")),
    }
}

pub(super) fn read<T>(
    setting: &'static Setting<T>,
    recorder: &mut Recorder,
    env: &mut RegisteredLookup<impl FnMut(&str) -> Result<String, VarError>>,
) -> Result<(Option<String>, Origin), String> {
    let result = env.read(setting, recorder);
    let value = unicode(setting.descriptor().name(), result)?;
    let origin = standalone_origin(value.is_some());
    Ok((value, origin))
}
