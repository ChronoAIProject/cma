//! Observe the settings consumed by the original gateway startup path.
use cma_effective_config::{
    Mode, Origin, ProcessEnv, Protected, PublicProjection, Reason, Recorder, Setting,
    StartupMetadata, StartupSnapshotCell, State,
};
use std::{cell::RefCell, env::VarError, ffi::OsString, future::Future};

pub(crate) mod origins;
pub(crate) mod readback;
pub(crate) mod registry;
mod sink;
pub(crate) use sink::Completion;

tokio::task_local! {
    static STARTUP: RefCell<Option<Recorder>>;
}

pub struct StartupConfiguration(RefCell<Option<Recorder>>);

impl StartupConfiguration {
    pub(crate) fn new() -> Self {
        let mut recorder = new_recorder();
        recorder.mark(
            &registry::RUST_LOG,
            State::NotApplicable(Reason::OutsideScope),
        );
        Self(RefCell::new(Some(recorder)))
    }

    pub(crate) fn during_logging(initialize: impl FnOnce()) -> Self {
        // Bootstrap logging runs before the Tokio runtime exists.
        let recorder = STARTUP.sync_scope(RefCell::new(Some(new_recorder())), || {
            initialize();
            STARTUP.with(RefCell::take)
        });
        Self(RefCell::new(recorder))
    }

    pub(crate) async fn run<T>(self, startup: impl Future<Output = T>) -> T {
        STARTUP.scope(self.0, startup).await
    }
}

fn new_recorder() -> Recorder {
    Recorder::new(registry::registry(), Mode::Execution)
}

pub(crate) fn unicode<T>(setting: &'static Setting<T>) -> Result<String, VarError> {
    with_recorder(|recorder| ProcessEnv::unicode().read(setting, recorder))
}

pub(crate) fn native<T>(setting: &'static Setting<T>) -> Option<OsString> {
    with_recorder(|recorder| ProcessEnv::native().read(setting, recorder))
}

/// Operator command inputs share the startup descriptors and never publish a snapshot.
pub fn mongo_uri() -> Result<String, VarError> {
    unicode(&registry::CMAEG_MONGODB_URI)
}

pub fn mongo_database() -> Result<String, VarError> {
    unicode(&registry::CMAEG_MONGODB_DATABASE)
}

fn with_recorder<T>(read: impl FnOnce(&mut Recorder) -> T) -> T {
    let mut read = Some(read);
    if let Ok(Some(value)) = STARTUP.try_with(|capture| {
        capture
            .borrow_mut()
            .as_mut()
            .map(|recorder| read.take().expect("read once")(recorder))
    }) {
        return value;
    }
    read.expect("read not yet called")(&mut new_recorder())
}

pub(crate) fn origin<T, E>(input: &Result<T, E>) -> Origin {
    if input.is_ok() {
        Origin::Env
    } else {
        Origin::Default
    }
}

pub(crate) fn record(f: impl FnOnce(&mut Recorder)) {
    let _ = STARTUP.try_with(|capture| {
        if let Some(recorder) = capture.borrow_mut().as_mut() {
            f(recorder);
        }
    });
}

pub(crate) fn resolved<T: PublicProjection + Copy>(
    setting: &'static Setting<T>,
    value: T,
    source: Origin,
) -> T {
    record(|recorder| recorder.resolve(setting, value, source));
    value
}

pub(crate) fn effect(setting: &'static Setting<bool>, value: bool) -> bool {
    resolved(setting, value, Origin::Derived)
}

pub(crate) fn protected(setting: &'static Setting<Protected>) -> Result<String, VarError> {
    let value = unicode(setting);
    masked(setting, origin(&value));
    value
}

pub(crate) fn conditional<T>(setting: &'static Setting<T>) {
    record(|recorder| recorder.mark(setting, State::NotApplicable(Reason::ConditionDisabled)));
}

pub(crate) fn parsed_bool<E>(
    setting: &'static Setting<bool>,
    parse: impl FnOnce(Result<String, VarError>) -> Result<bool, E>,
) -> Result<bool, E> {
    let input = unicode(setting);
    let source = origin(&input);
    parse(input).map(|value| resolved(setting, value, source))
}

pub(crate) fn masked(setting: &'static Setting<Protected>, source: Origin) {
    record(|recorder| recorder.observe_secret(setting, source));
}

pub(crate) fn publish(cell: &StartupSnapshotCell) -> Completion {
    let Ok(Some(recorder)) = STARTUP.try_with(RefCell::take) else {
        return Completion::default();
    };
    let snapshot = StartupMetadata::current(crate::http::readiness::BUILD_SHA.unwrap_or_default())
        .and_then(|metadata| recorder.freeze(metadata));
    let Ok(snapshot) = snapshot else {
        tracing::warn!("effective_config_encoding_failed");
        return Completion::default();
    };
    if !snapshot.hash_complete() {
        tracing::warn!("effective_config_coverage_incomplete");
    }
    cell.install(snapshot)
        .map_or_else(Completion::default, sink::emit)
}
