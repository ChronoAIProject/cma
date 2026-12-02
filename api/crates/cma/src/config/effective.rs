//! Adapt the existing parsers to the typed startup snapshot registry.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    env::VarError,
    sync::OnceLock,
};

use cma_effective_config::{
    Bundle, Descriptor, Labels, Mode, Origin, ProcessEnv, Protected, ReadPhase, Reason, Recorder,
    RegisteredLookup, Registry, Scope, SecretSlot, Service, Setting, State,
};

use super::{
    bundle::standalone_origin, diagnostic_settings, input, BackendFreeConfig, Config, StartupConfig,
};

mod flags;
mod late;
mod operator;
mod protected;
mod scalars;

cma_effective_config::settings! {
    SPECIAL {
        NUMBERED_FEATURE_BUNDLES: SecretSlot = Setting::secret_slot("bundle.feature_switches.parts", Scope::Serve, ReadPhase::Conditional);
        CHRONO_RUNTIME_SWITCH_SOURCE: Labels = Setting::labels("CHRONO_RUNTIME_SWITCH_SOURCE", Scope::Serve, ReadPhase::Startup, &["environment", "platform"]);
        CHRONO_FEATURE_SWITCHES: Bundle = Setting::bundle("CHRONO_FEATURE_SWITCHES", Scope::Serve, ReadPhase::Startup);
        CHRONO_REPOSITORY_RUNTIME_IMAGES: Bundle = Setting::bundle("CHRONO_REPOSITORY_RUNTIME_IMAGES", Scope::Execution, ReadPhase::Startup);
        CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED: bool = Setting::boolean("CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED", Scope::Execution, ReadPhase::Startup);
        CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED: bool = Setting::boolean("CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED", Scope::Serve, ReadPhase::Startup);
        pub(crate) CHRONO_SANDBOX_PROVIDER: Labels = Setting::labels("CHRONO_SANDBOX_PROVIDER", Scope::Serve, ReadPhase::Startup, &["opensandbox", "agent-sandbox", "none"]);
        CHRONO_AUTH_MODE: Labels = Setting::labels("CHRONO_AUTH_MODE", Scope::Serve, ReadPhase::Startup, &["provider", "trusted"]);
        CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES: Labels = Setting::labels("CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES", Scope::Execution, ReadPhase::Startup, &["disabled", "canary", "all"]);
        CHRONO_STAGING_AGENT_INSPECTION_REFUSAL: Protected = Setting::protected("CHRONO_STAGING_AGENT_INSPECTION_REFUSAL", Scope::Execution, ReadPhase::Conditional);
        CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED: bool = Setting::boolean("CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED", Scope::Serve, ReadPhase::Startup);
        pub(crate) BILLING_CLIENT_ID: SecretSlot = Setting::secret_slot("producer.funding.client_id", Scope::Execution, ReadPhase::Conditional);
        pub(crate) BILLING_CLIENT_SECRET: SecretSlot = Setting::secret_slot("producer.funding.client_secret", Scope::Execution, ReadPhase::Conditional);
    }
}

fn registry() -> Registry {
    static DESCRIPTORS: OnceLock<Box<[&'static Descriptor]>> = OnceLock::new();
    let entries = DESCRIPTORS.get_or_init(|| {
        [
            SPECIAL,
            flags::DESCRIPTORS,
            scalars::DESCRIPTORS,
            protected::DESCRIPTORS,
            diagnostic_settings::DESCRIPTORS,
            late::DESCRIPTORS,
            operator::DESCRIPTORS,
        ]
        .into_iter()
        .flatten()
        .copied()
        .collect()
    });
    Registry::new(Service::AgentManager, entries)
}

#[derive(Clone, Copy)]
enum Input {
    Bool(&'static Setting<bool>),
    Protected(&'static Setting<Protected>),
    Bundle(&'static Setting<Bundle>),
    Unsigned(&'static Setting<u64>),
    OptionalUnsigned(&'static Setting<Option<u64>>),
    Duration(&'static Setting<std::time::Duration>),
    OptionalDuration(&'static Setting<Option<std::time::Duration>>),
    Labels(&'static Setting<Labels>),
}

impl Input {
    // The finite set of handles is generated with the declaration table.
    // This bridge preserves the original lookup callback used by the parsers.
    fn lookup(name: &str) -> Option<Self> {
        flags::input(name)
            .or_else(|| scalars::input(name))
            .or_else(|| protected::input(name))
            .or_else(|| {
                Some(match name {
                    "CHRONO_RUNTIME_SWITCH_SOURCE" => Self::Labels(&CHRONO_RUNTIME_SWITCH_SOURCE),
                    "CHRONO_FEATURE_SWITCHES" => Self::Bundle(&CHRONO_FEATURE_SWITCHES),
                    "CHRONO_REPOSITORY_RUNTIME_IMAGES" => {
                        Self::Bundle(&CHRONO_REPOSITORY_RUNTIME_IMAGES)
                    }
                    "CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED" => {
                        Self::Bool(&CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED)
                    }
                    "CHRONO_AUTH_MODE" => Self::Labels(&CHRONO_AUTH_MODE),
                    "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES" => {
                        Self::Labels(&CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES)
                    }
                    "CHRONO_STAGING_AGENT_INSPECTION_REFUSAL" => {
                        Self::Protected(&CHRONO_STAGING_AGENT_INSPECTION_REFUSAL)
                    }
                    "CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED" => {
                        Self::Bool(&CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED)
                    }
                    "CHRONO_ENVIRONMENT" => Self::Protected(&late::DEPLOYMENT_ENVIRONMENT),
                    "CHRONO_SANDBOX_PROVIDER" => Self::Labels(&CHRONO_SANDBOX_PROVIDER),
                    _ => return None,
                })
            })
    }

    fn descriptor(self) -> &'static Descriptor {
        match self {
            Self::Bool(setting) => setting.descriptor(),
            Self::Protected(setting) => setting.descriptor(),
            Self::Bundle(setting) => setting.descriptor(),
            Self::Unsigned(setting) => setting.descriptor(),
            Self::OptionalUnsigned(setting) => setting.descriptor(),
            Self::Duration(setting) => setting.descriptor(),
            Self::OptionalDuration(setting) => setting.descriptor(),
            Self::Labels(setting) => setting.descriptor(),
        }
    }

    fn read(
        self,
        recorder: &mut Recorder,
        env: &mut RegisteredLookup<impl FnMut(&str) -> Result<String, VarError>>,
    ) -> Result<(Option<String>, Origin), String> {
        match self {
            Self::Bool(setting) => input::read(setting, recorder, env),
            Self::Protected(setting) => input::read(setting, recorder, env),
            Self::Bundle(setting) => input::read(setting, recorder, env),
            Self::Unsigned(setting) => input::read(setting, recorder, env),
            Self::OptionalUnsigned(setting) => input::read(setting, recorder, env),
            Self::Duration(setting) => input::read(setting, recorder, env),
            Self::OptionalDuration(setting) => input::read(setting, recorder, env),
            Self::Labels(setting) => input::read(setting, recorder, env),
        }
    }
}

#[derive(Default)]
struct Sources {
    selected: BTreeMap<&'static str, Origin>,
}

impl Sources {
    fn origin<T>(&self, setting: &'static Setting<T>) -> Option<Origin> {
        self.selected.get(setting.descriptor().name()).copied()
    }

    fn select(&mut self, name: &'static str, source: Origin) {
        self.selected.insert(name, source);
    }
}

fn observe_protected(
    setting: &'static Setting<Protected>,
    reads: &Sources,
    recorder: &mut Recorder,
) {
    if let Some(source) = reads.origin(setting) {
        let origin = if source == Origin::Env
            && matches!(
                setting.descriptor().name(),
                "CHRONO_SANDBOX_API_KEY_FILE" | "CHRONO_RUNTIME_MIGRATION_POLICY_FILE"
            ) {
            Origin::SecretFile
        } else {
            source
        };
        recorder.observe_secret(setting, origin);
    } else {
        recorder.mark(setting, State::NotApplicable(Reason::ConditionDisabled));
    }
}

struct CapturedInput<R> {
    lookup: RegisteredLookup<R>,
    registration: Recorder,
    sources: Sources,
}

impl<R> CapturedInput<R>
where
    R: FnMut(&str) -> Result<String, VarError>,
{
    fn new(lookup: RegisteredLookup<R>) -> Self {
        Self {
            lookup,
            // Mode is resolved by the existing parser. This recorder validates
            // reads during parsing without assuming which mode will be served.
            registration: Recorder::new(registry(), Mode::Execution),
            sources: Sources::default(),
        }
    }

    fn read(&mut self, name: &str) -> input::LookupResult {
        if name.starts_with(super::feature_switches::PART_PREFIX) {
            let value =
                self.lookup
                    .dynamic_secret(&NUMBERED_FEATURE_BUNDLES, name, &mut self.registration);
            let value = input::unicode(name, value)?;
            self.sources.select(
                NUMBERED_FEATURE_BUNDLES.descriptor().name(),
                standalone_origin(value.is_some()),
            );
            return Ok(value);
        }
        let binding = Input::lookup(name).ok_or("startup setting is not registered")?;
        let (value, origin) = binding.read(&mut self.registration, &mut self.lookup)?;
        self.sources.select(binding.descriptor().name(), origin);
        Ok(value)
    }

    fn observe_selection(&mut self, name: &str, origin: Origin) {
        if let Some(binding) = Input::lookup(name) {
            self.sources.select(binding.descriptor().name(), origin);
        }
    }

    fn billing_credential(
        &mut self,
        slot: &'static Setting<SecretSlot>,
        name: &str,
    ) -> input::LookupResult {
        let value = self
            .lookup
            .dynamic_secret(slot, name, &mut self.registration);
        let value = input::unicode(slot.descriptor().name(), value)?;
        self.sources
            .select(slot.descriptor().name(), standalone_origin(value.is_some()));
        Ok(value)
    }
}

pub(crate) fn parse(log_filter: Origin) -> Result<(StartupConfig, Recorder), String> {
    let mut input = CapturedInput::new(ProcessEnv::unicode());
    let names = ProcessEnv::names_with_prefix(
        &NUMBERED_FEATURE_BUNDLES,
        super::feature_switches::PART_PREFIX,
        &mut input.registration,
    );
    parse_with_names(input, names, log_filter)
}

#[cfg(test)]
fn parse_from(
    lookup: RegisteredLookup<impl FnMut(&str) -> Result<String, VarError>>,
    log_filter: Origin,
) -> Result<(StartupConfig, Recorder), String> {
    parse_with_names(CapturedInput::new(lookup), [], log_filter)
}

fn parse_with_names(
    input: CapturedInput<impl FnMut(&str) -> Result<String, VarError>>,
    names: impl IntoIterator<Item = String>,
    log_filter: Origin,
) -> Result<(StartupConfig, Recorder), String> {
    let input = RefCell::new(input);
    let credential = Cell::new(None);
    let credential_slot = || match credential.get() {
        Some(super::sandbox_billing::Credential::ClientId) => Some(&BILLING_CLIENT_ID),
        Some(super::sandbox_billing::Credential::ClientSecret) => Some(&BILLING_CLIENT_SECRET),
        None => None,
    };
    // Credential references also pass through the original bundle selection.
    let config = StartupConfig::parse(
        |name| {
            let mut input = input.borrow_mut();
            match credential_slot() {
                Some(slot) => input.billing_credential(slot, name),
                None => input.read(name),
            }
        },
        names,
        &|name, origin| {
            let mut input = input.borrow_mut();
            match credential_slot() {
                Some(slot) => input.sources.select(slot.descriptor().name(), origin),
                None => input.observe_selection(name, origin),
            }
        },
        Some(&credential),
    )?;
    let reads = input.into_inner().sources;
    let (mode, provider) = match &config {
        StartupConfig::Execution(config) => (
            Mode::Execution,
            usize::from(config.runtime.allocate_agent_sandbox),
        ),
        StartupConfig::BackendFree(_) => (Mode::BackendFree, 2),
    };
    let mut recorder = Recorder::new(registry(), mode);
    recorder.observe_secret(&diagnostic_settings::RUST_LOG, log_filter);
    for setting in [&CHRONO_FEATURE_SWITCHES, &CHRONO_REPOSITORY_RUNTIME_IMAGES] {
        if let Some(origin) = reads.origin(setting) {
            recorder.observe_bundle(setting, origin);
        }
    }
    if let Some(origin) = reads.origin(&CHRONO_SANDBOX_PROVIDER) {
        recorder.resolve_label(&CHRONO_SANDBOX_PROVIDER, provider, origin);
    }
    for setting in [
        &CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED,
        &CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED,
    ] {
        recorder.mark(setting, State::IgnoredCompat(Reason::CompatibilityInput));
    }
    for setting in [&BILLING_CLIENT_ID, &BILLING_CLIENT_SECRET] {
        if let Some(origin) = reads.origin(setting) {
            recorder.observe_dynamic_secret(setting, origin);
        } else {
            recorder.mark(setting, State::NotApplicable(Reason::ConditionDisabled));
        }
    }
    if let Some(origin) = reads.origin(&NUMBERED_FEATURE_BUNDLES) {
        recorder.observe_dynamic_secret(&NUMBERED_FEATURE_BUNDLES, origin);
    } else {
        recorder.mark(
            &NUMBERED_FEATURE_BUNDLES,
            State::NotApplicable(Reason::ConditionDisabled),
        );
    }
    let switch_source = match &config {
        StartupConfig::Execution(c) => c.runtime_switch_source,
        StartupConfig::BackendFree(c) => c.runtime_switch_source,
    };
    if let Some(origin) = reads.origin(&CHRONO_RUNTIME_SWITCH_SOURCE) {
        recorder.resolve_label(
            &CHRONO_RUNTIME_SWITCH_SOURCE,
            usize::from(matches!(
                switch_source,
                cma_runtime_policy::SourceMode::Platform
            )),
            origin,
        );
    }
    flags::observe(&config, &reads, &mut recorder);
    scalars::observe(&config, &reads, &mut recorder);
    observe_protected(&late::DEPLOYMENT_ENVIRONMENT, &reads, &mut recorder);
    protected::observe(&reads, &mut recorder);
    observe_mode(&config, &reads, &mut recorder);
    if matches!(&config, StartupConfig::Execution(config) if config.features.bounded_transcript_reads)
    {
        recorder.mark(
            &late::TRANSCRIPT_FALLBACK,
            State::NotApplicable(Reason::ConditionDisabled),
        );
    }
    Ok((config, recorder))
}

fn observe_mode(config: &StartupConfig, reads: &Sources, recorder: &mut Recorder) {
    let (auth, schema) = match config {
        StartupConfig::Execution(config) => {
            let updates = match config.features.managed_machine_updates {
                super::ManagedMachineUpdates::Disabled => 0,
                super::ManagedMachineUpdates::Canary(_) => 1,
                super::ManagedMachineUpdates::All => 2,
            };
            if let Some(origin) = reads.origin(&CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES) {
                recorder.resolve_label(&CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES, updates, origin);
            }
            match reads.origin(&CHRONO_STAGING_AGENT_INSPECTION_REFUSAL) {
                Some(origin) if config.runtime.inspection_refusal.is_some() => {
                    recorder.observe_secret(&CHRONO_STAGING_AGENT_INSPECTION_REFUSAL, origin);
                }
                Some(Origin::Env) => {
                    recorder.mark(
                        &CHRONO_STAGING_AGENT_INSPECTION_REFUSAL,
                        State::IgnoredCompat(Reason::StagingOnly),
                    );
                }
                _ => {
                    recorder.mark(
                        &CHRONO_STAGING_AGENT_INSPECTION_REFUSAL,
                        State::NotApplicable(Reason::ConditionDisabled),
                    );
                }
            }
            if config
                .sandbox_billing
                .as_ref()
                .is_none_or(|billing| billing.client_credentials.is_some())
            {
                recorder.mark(
                    &late::FUNDING_TOKEN,
                    State::NotApplicable(Reason::ConditionDisabled),
                );
            }
            if config
                .usage_export
                .as_ref()
                .is_none_or(|usage| usage.client_credentials.is_some())
            {
                recorder.mark(
                    &late::USAGE_TOKEN,
                    State::NotApplicable(Reason::ConditionDisabled),
                );
            }
            (&config.auth_mode, config.startup_schema_mode)
        }
        StartupConfig::BackendFree(config) => {
            (&config.authentication.auth_mode, config.startup_schema)
        }
    };
    if let Some(origin) = reads.origin(&CHRONO_AUTH_MODE) {
        recorder.resolve_label(
            &CHRONO_AUTH_MODE,
            usize::from(matches!(auth, crate::auth::AuthMode::Trusted { .. })),
            origin,
        );
    }
    if let Some(origin) = reads.origin(&CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED) {
        recorder.resolve(
            &CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED,
            schema == super::StartupSchemaMode::Enforce,
            origin,
        );
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod readback_tests;
