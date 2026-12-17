//! Capture which input the existing lookup parser consumed, without storing it.
use super::{masked, origin, resolved, unicode};
use cma_effective_config::{Origin, Protected, PublicProjection, Setting};
use std::{cell::RefCell, collections::BTreeMap, env::VarError};

#[derive(Default)]
pub(crate) struct Origins(RefCell<BTreeMap<&'static str, Origin>>);

impl Origins {
    pub(crate) fn read<T>(&self, setting: &'static Setting<T>) -> Result<String, VarError> {
        let input = unicode(setting);
        self.0
            .borrow_mut()
            .insert(setting.descriptor().name(), origin(&input));
        input
    }

    pub(crate) fn source<T>(&self, setting: &'static Setting<T>) -> Origin {
        self.0
            .borrow()
            .get(setting.descriptor().name())
            .copied()
            .unwrap_or(Origin::Default)
    }

    pub(crate) fn resolve<T: PublicProjection + Copy>(
        &self,
        setting: &'static Setting<T>,
        value: T,
    ) {
        resolved(setting, value, self.source(setting));
    }

    pub(crate) fn masked(&self, setting: &'static Setting<Protected>) {
        masked(setting, self.source(setting));
    }
}
