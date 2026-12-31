//! What became of one media job, classified from facts the gateway observed
//! itself: who killed it, how it exited, the CPU it used and its output.
//!
//! The job's stderr is never kept: only a class matched on fixed substrings
//! of its first 4 KiB survives, because decoder messages can quote input.
use std::fmt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outcome_spec.rs");

/// SIGKILL, the signal the kernel's CPU limit and every gateway kill send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SIGKILL: i32 = 9;
/// The wrapper's exit status when it could not sandbox itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_EXIT: i32 = 125;
/// The stderr prefix inspected for a class.
pub const STDERR_HEAD: usize = 4096;

/// The outcome of one job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransformOutcome {
    Ok,
    /// The gateway killed it at its deadline.
    Timeout,
    /// An otherwise unattributed SIGKILL at or above the hard CPU limit.
    CpuLimit,
    /// The memory watchdog killed it.
    ResourceLimit,
    /// A SIGKILL without evidence of a known limit.
    Killed,
    ExitNonzero,
    OutputInvalid,
    /// It could not be started, sandboxed or observed.
    SandboxUnavailable,
}

impl TransformOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Timeout => "timeout",
            Self::CpuLimit => "cpu_limit",
            Self::ResourceLimit => "resource_limit",
            Self::Killed => "killed",
            Self::ExitNonzero => "exit_nonzero",
            Self::OutputInvalid => "output_invalid",
            Self::SandboxUnavailable => "sandbox_unavailable",
        }
    }
}

impl fmt::Display for TransformOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How a reaped job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

/// What the stderr head says, as far as the reason a caller gets depends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StderrClass {
    #[default]
    None,
    InvalidData,
    UnsupportedCodec,
    Other,
}

const INVALID_DATA: [&str; 1] = ["Invalid data found when processing input"];
const UNSUPPORTED_CODEC: [&str; 3] = [
    "Decoder not found",
    "Unknown decoder",
    "could not find codec parameters",
];

impl StderrClass {
    /// The class of `stderr`, judged on its first [`STDERR_HEAD`] bytes.
    pub fn of(stderr: &[u8]) -> Self {
        let head = &stderr[..stderr.len().min(STDERR_HEAD)];
        if head.is_empty() {
            return Self::None;
        }
        let contains = |needles: &[&str]| {
            needles.iter().any(|needle| {
                head.windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            })
        };
        if contains(&INVALID_DATA) {
            Self::InvalidData
        } else if contains(&UNSUPPORTED_CODEC) {
            Self::UnsupportedCodec
        } else {
            Self::Other
        }
    }
}

/// The hard limit and the matching Linux process profiling clock at exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CpuLimitSample {
    pub hard_seconds: u64,
    pub profile_seconds: u64,
}

/// The facts [`classify`] decides from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClassifyInput {
    /// The gateway killed the job at its deadline.
    pub deadline_killed: bool,
    /// The memory watchdog killed the job.
    pub watchdog_killed: bool,
    /// The gateway killed the job because its stdout passed the cap.
    pub overflow_killed: bool,
    pub exit: Exit,
    /// Absent when the profiling clock could not be read before reaping.
    pub cpu_limit: Option<CpuLimitSample>,
    /// Whether the output passed the caller's validation.
    pub output_valid: bool,
}

/// Classify one reaped job, in a fixed order: the gateway's deadline kill,
/// the watchdog's kill, the gateway's output kill, then the exit and output.
/// An otherwise unattributed SIGKILL needs a profiling clock sample at or
/// above the hard limit to be classified as a CPU-limit failure.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures classified_outcome(*input, outcome)))]
pub fn classify(input: &ClassifyInput) -> TransformOutcome {
    if input.deadline_killed {
        TransformOutcome::Timeout
    } else if input.watchdog_killed {
        TransformOutcome::ResourceLimit
    } else if input.overflow_killed {
        TransformOutcome::OutputInvalid
    } else {
        match input.exit {
            Exit::Code(SANDBOX_EXIT) => TransformOutcome::SandboxUnavailable,
            Exit::Signal(SIGKILL) => match input.cpu_limit {
                Some(sample) if sample.profile_seconds >= sample.hard_seconds => {
                    TransformOutcome::CpuLimit
                }
                _ => TransformOutcome::Killed,
            },
            Exit::Code(0) if input.output_valid => TransformOutcome::Ok,
            Exit::Code(0) => TransformOutcome::OutputInvalid,
            _ => TransformOutcome::ExitNonzero,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: ClassifyInput = ClassifyInput {
        deadline_killed: false,
        watchdog_killed: false,
        overflow_killed: false,
        exit: Exit::Code(0),
        cpu_limit: None,
        output_valid: true,
    };

    const AT_LIMIT: CpuLimitSample = CpuLimitSample {
        hard_seconds: 20,
        profile_seconds: 20,
    };

    fn with(edit: impl FnOnce(&mut ClassifyInput)) -> TransformOutcome {
        let mut input = CLEAN;
        edit(&mut input);
        classify(&input)
    }

    #[test]
    fn every_rule_in_order() {
        let all = |input: &mut ClassifyInput| {
            input.deadline_killed = true;
            input.watchdog_killed = true;
            input.overflow_killed = true;
            input.exit = Exit::Signal(SIGKILL);
            input.cpu_limit = Some(AT_LIMIT);
            input.output_valid = false;
        };
        assert_eq!(with(all), TransformOutcome::Timeout);
        assert_eq!(
            with(|input| {
                all(input);
                input.deadline_killed = false;
            }),
            TransformOutcome::ResourceLimit
        );
        assert_eq!(
            with(|input| {
                all(input);
                input.deadline_killed = false;
                input.watchdog_killed = false;
            }),
            TransformOutcome::OutputInvalid
        );
        assert_eq!(
            with(|input| {
                input.exit = Exit::Code(125);
                input.cpu_limit = Some(AT_LIMIT);
            }),
            TransformOutcome::SandboxUnavailable
        );
        for profile_seconds in [20, 21] {
            assert_eq!(
                with(|input| {
                    input.exit = Exit::Signal(9);
                    input.cpu_limit = Some(CpuLimitSample {
                        hard_seconds: 20,
                        profile_seconds,
                    });
                }),
                TransformOutcome::CpuLimit
            );
        }
        assert_eq!(
            with(|input| input.exit = Exit::Signal(9)),
            TransformOutcome::Killed
        );
        assert_eq!(
            with(|input| {
                input.exit = Exit::Signal(9);
                input.cpu_limit = Some(CpuLimitSample {
                    hard_seconds: 20,
                    profile_seconds: 19,
                });
            }),
            TransformOutcome::Killed
        );
        for exit in [Exit::Code(1), Exit::Code(255), Exit::Signal(11)] {
            assert_eq!(
                with(|input| {
                    input.exit = exit;
                    input.cpu_limit = Some(AT_LIMIT);
                }),
                TransformOutcome::ExitNonzero
            );
        }
        assert_eq!(
            with(|input| input.output_valid = false),
            TransformOutcome::OutputInvalid
        );
        assert_eq!(classify(&CLEAN), TransformOutcome::Ok);
        assert_eq!(
            with(|input| input.cpu_limit = Some(AT_LIMIT)),
            TransformOutcome::Ok
        );
    }

    #[test]
    fn stderr_classes_keep_only_the_class() {
        assert_eq!(StderrClass::of(b""), StderrClass::None);
        assert_eq!(
            StderrClass::of(b"[mov] input: Invalid data found when processing input\n"),
            StderrClass::InvalidData
        );
        for message in [
            &b"Decoder not found"[..],
            b"Unknown decoder 'x'",
            b"could not find codec parameters for stream 0",
        ] {
            assert_eq!(StderrClass::of(message), StderrClass::UnsupportedCodec);
        }
        assert_eq!(StderrClass::of(b"something else"), StderrClass::Other);
        let mut late = vec![b'x'; STDERR_HEAD];
        late.extend_from_slice(b"Invalid data found when processing input");
        assert_eq!(StderrClass::of(&late), StderrClass::Other);
    }

    #[test]
    fn outcomes_have_stable_names() {
        let names: Vec<_> = [
            TransformOutcome::Ok,
            TransformOutcome::Timeout,
            TransformOutcome::CpuLimit,
            TransformOutcome::ResourceLimit,
            TransformOutcome::Killed,
            TransformOutcome::ExitNonzero,
            TransformOutcome::OutputInvalid,
            TransformOutcome::SandboxUnavailable,
        ]
        .iter()
        .map(TransformOutcome::to_string)
        .collect();
        assert_eq!(
            names,
            [
                "ok",
                "timeout",
                "cpu_limit",
                "resource_limit",
                "killed",
                "exit_nonzero",
                "output_invalid",
                "sandbox_unavailable"
            ]
        );
    }
}
