//! A fixed isolated control relay performs only stdio/socket I/O. Unknown
//! Python processes, altered argv and a different interpreter remain writers.
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[path = "writer_control_relay_maps.rs"]
mod maps;

use maps::{
    binfmt_translator, validated_executable_maps, FileIdentity, Image, MappedImage, OwnedImage,
    Translator, TranslatorMode,
};
#[cfg(test)]
use maps::{device_numbers, loader_base, parse_maps};
#[cfg(any(target_os = "linux", test))]
use maps::{library_path, root_owned_read_only};

#[cfg(target_os = "linux")]
pub(crate) fn is_nonwriting_relay(pid: i32) -> Result<bool, String> {
    let process = std::path::PathBuf::from(format!("/proc/{pid}"));
    inspect(&process, &LiveHost)
}

/// The supervisor's view of its own execution environment.
trait Host {
    /// The binfmt_misc translator executing this supervisor, if any.
    fn translator(&self) -> Result<Option<Translator>, String>;
    /// Whether `path` is a root-owned, non-writable shared library with `identity`.
    fn trusted_library(&self, path: &[u8], identity: FileIdentity) -> Result<bool, String>;
    /// The supervisor binary itself, used to exempt `layer4-runtime --relay`.
    fn self_executable(&self) -> Result<Option<(std::path::PathBuf, FileIdentity)>, String> {
        Ok(None)
    }
    /// Runs after the first validated observation and before revalidation.
    fn before_revalidation(&self) {}
    /// Runs after reading an observation's evidence and before its closing start-time check.
    fn before_closing_start_check(&self) {}
}

#[cfg(target_os = "linux")]
struct LiveHost;

#[cfg(target_os = "linux")]
impl Host for LiveHost {
    fn translator(&self) -> Result<Option<Translator>, String> {
        translator_from_proc(Path::new("/proc/self"))
    }

    fn trusted_library(&self, path: &[u8], identity: FileIdentity) -> Result<bool, String> {
        if !library_path(path) {
            return Ok(false);
        }
        use std::os::unix::fs::MetadataExt;
        match std::fs::metadata(std::ffi::OsStr::from_bytes(path)) {
            Ok(file) => Ok(FileIdentity::of(&file) == identity
                && root_owned_read_only(file.uid(), file.mode())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("inspect mapped library: {error}")),
        }
    }

    fn self_executable(&self) -> Result<Option<(std::path::PathBuf, FileIdentity)>, String> {
        // Under binfmt_misc (e.g. Rosetta), `/proc/self/exe` points to the
        // translator rather than the supervisor binary itself. Resolve the
        // pinned supervisor binary path first so translated self-relays go
        // through full executable-map verification instead of matching the
        // translator path directly.
        let default_program = Path::new(cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM);
        let path = match std::fs::canonicalize(default_program) {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::read_link(Path::new("/proc/self/exe"))
                    .map_err(|err| format!("read supervisor executable link: {err}"))?
            }
            Err(error) => {
                return Err(format!("canonicalize supervisor executable: {error}"));
            }
        };
        let metadata = std::fs::metadata(&path)
            .map_err(|error| format!("stat supervisor executable: {error}"))?;
        Ok(Some((path, FileIdentity::of(&metadata))))
    }
}

/// Inspect `/proc/self` for an active binfmt_misc translator, stating `exe`
/// directly so `F` (fix-binary) translators outside the mount namespace work.
fn translator_from_proc(proc_self: &Path) -> Result<Option<Translator>, String> {
    let exe = proc_self.join("exe");
    let own_path = std::fs::read_link(&exe)
        .map_err(|error| format!("read supervisor executable link: {error}"))?;
    let own =
        std::fs::metadata(&exe).map_err(|error| format!("stat supervisor executable: {error}"))?;
    let maps = std::fs::read(proc_self.join("maps"))
        .map_err(|error| format!("inspect supervisor mappings: {error}"))?;
    let auxv = std::fs::read(proc_self.join("auxv"))
        .map_err(|error| format!("inspect supervisor auxiliary vector: {error}"))?;
    let command = read_command(&proc_self.join("cmdline"))
        .map_err(|error| format!("inspect supervisor command line: {error}"))?;
    let argv0 = command
        .iter()
        .position(|byte| *byte == 0)
        .filter(|end| *end > 0)
        .map(|end| &command[..end]);
    let own = Image {
        path: own_path.as_os_str().as_bytes(),
        identity: FileIdentity::of(&own),
    };
    binfmt_translator(&maps, own, maps::loader_base(&auxv)?, argv0)
}

/// Exempt a process only after two complete, independently validated
/// observations of the same process lifetime agree on start time, argv,
/// executable and interpreter identities, translator authority, and every
/// executable mapping.
fn inspect(process: &Path, host: &impl Host) -> Result<bool, String> {
    let first = match observe(process, host, None)? {
        Observed::Valid(observation) => observation,
        Observed::Writer => return Ok(false),
        Observed::Exited => return Ok(true),
    };
    host.before_revalidation();
    match observe(process, host, Some(first.started))? {
        Observed::Valid(second) => Ok(second == first),
        Observed::Writer => Ok(false),
        Observed::Exited => Ok(true),
    }
}

fn observe(
    process: &Path,
    host: &impl Host,
    prior_started: Option<u64>,
) -> Result<Observed<Observation>, String> {
    let started = match start_time(process) {
        Ok(started) => started,
        Err(error) if vanished(&error) => return Ok(Observed::Exited),
        Err(error) => return Err(format!("inspect potential control relay start: {error}")),
    };
    if prior_started.is_some_and(|prior| prior != started) {
        return Ok(Observed::Writer);
    }
    let command = match read_command(&process.join("cmdline")) {
        Ok(command) => command,
        Err(error) => return check_vanished(process, &error, "inspect potential control relay"),
    };
    let self_match = if let Some((expected, identity)) = host.self_executable()? {
        let expected_bytes = expected.as_os_str().as_bytes();
        let self_native = matches_self_relay_command_line(&command, expected_bytes);
        let self_translated = translated_self_relay_command(&command, expected_bytes);
        if self_native || self_translated.is_some() {
            let interpreter = OwnedImage {
                path: expected_bytes.to_vec(),
                identity,
            };
            Some((self_native, self_translated, expected, interpreter))
        } else {
            None
        }
    } else {
        None
    };
    let (native, translated_prefix, expected, interpreter) = if let Some(matched) = self_match {
        matched
    } else {
        let python_native = cma_runtime_wire::runtime_control_relay::matches_command_line(&command);
        let python_translated = translated_command(&command);
        if !python_native && python_translated.is_none() {
            return Ok(Observed::Writer);
        }
        let expected = std::fs::canonicalize(cma_runtime_wire::runtime_control_relay::PROGRAM)
            .map_err(|error| format!("inspect pinned control relay interpreter: {error}"))?;
        let pinned = std::fs::metadata(&expected)
            .map_err(|error| format!("inspect pinned control relay interpreter: {error}"))?;
        let interpreter = OwnedImage {
            path: expected.as_os_str().as_bytes().to_vec(),
            identity: FileIdentity::of(&pinned),
        };
        (python_native, python_translated, expected, interpreter)
    };
    let executable = match std::fs::read_link(process.join("exe")) {
        Ok(executable) => executable,
        Err(error) => return check_vanished(process, &error, "inspect control relay executable"),
    };
    let running = match std::fs::metadata(process.join("exe")) {
        Ok(running) => FileIdentity::of(&running),
        Err(error) => {
            return check_vanished(process, &error, "inspect control relay executable identity")
        }
    };
    let executable_bytes = executable.as_os_str().as_bytes().to_vec();
    let translated = if native && executable == expected {
        if running != interpreter.identity {
            return Ok(Observed::Writer);
        }
        None
    } else {
        let candidate = Candidate {
            translated_prefix,
            executable: Image {
                path: &executable_bytes,
                identity: running,
            },
            interpreter: interpreter.as_ref(),
            native_command: native,
        };
        match observe_translated(process, candidate, host)? {
            Observed::Valid(proof) => Some(proof),
            Observed::Writer => return Ok(Observed::Writer),
            Observed::Exited => return Ok(Observed::Exited),
        }
    };
    host.before_closing_start_check();
    let closing = match start_time(process) {
        Ok(closing) => closing,
        Err(error) if vanished(&error) => return Ok(Observed::Exited),
        Err(error) => return Err(format!("revalidate control relay start: {error}")),
    };
    if closing != started {
        return Ok(Observed::Writer);
    }
    Ok(Observed::Valid(Observation {
        started,
        command,
        executable: executable_bytes,
        executable_identity: running,
        interpreter,
        translated,
    }))
}

/// Treat a missing proc entry as process exit only after confirming that the
/// process itself has vanished from `/proc/<pid>/stat`; any live process
/// (same or reused PID) remains a writer.
fn check_vanished<T>(
    process: &Path,
    error: &std::io::Error,
    context: &str,
) -> Result<Observed<T>, String> {
    if !vanished(error) {
        return Err(format!("{context}: {error}"));
    }
    match start_time(process) {
        Err(stat_error) if vanished(&stat_error) => Ok(Observed::Exited),
        Ok(_) => Ok(Observed::Writer),
        Err(stat_error) => Err(format!("confirm control relay exit: {stat_error}")),
    }
}

/// binfmt_misc without the preserve-argv0 flag prefixes the translator path
/// to the guest argv. Returns that one prefix when the rest is the exact relay.
fn translated_command(command: &[u8]) -> Option<&[u8]> {
    let end = command.iter().position(|byte| *byte == 0)?;
    let (translator, rest) = (&command[..end], &command[end + 1..]);
    (!translator.is_empty() && cma_runtime_wire::runtime_control_relay::matches_command_line(rest))
        .then_some(translator)
}

fn matches_self_relay_command_line(bytes: &[u8], expected_exe: &[u8]) -> bool {
    let Some(body) = bytes.strip_suffix(&[0]) else {
        return false;
    };
    let mut parts = body.split(|byte| *byte == 0);
    let Some(argv0) = parts.next() else {
        return false;
    };
    if argv0 != cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM.as_bytes()
        && argv0 != expected_exe
    {
        return false;
    }
    if parts.next() != Some(b"--relay".as_slice()) {
        return false;
    }
    match (parts.next(), parts.next(), parts.next()) {
        (None, None, None)
        | (Some(b"9090"), None, None)
        | (Some(b"--port"), Some(b"9090"), None) => true,
        _ => false,
    }
}

fn translated_self_relay_command<'a>(command: &'a [u8], expected_exe: &[u8]) -> Option<&'a [u8]> {
    let end = command.iter().position(|byte| *byte == 0)?;
    let (translator, rest) = (&command[..end], &command[end + 1..]);
    (!translator.is_empty() && matches_self_relay_command_line(rest, expected_exe))
        .then_some(translator)
}

struct Candidate<'a> {
    translated_prefix: Option<&'a [u8]>,
    executable: Image<'a>,
    interpreter: Image<'a>,
    native_command: bool,
}

/// Validate a translated relay observation under the supervisor's translator,
/// argv convention, pinned interpreter, trusted libraries, kernel pages and
/// exact supervisor code caches.
fn observe_translated(
    process: &Path,
    candidate: Candidate<'_>,
    host: &impl Host,
) -> Result<Observed<TranslatedObservation>, String> {
    let Some(translator) = host.translator()? else {
        return Ok(Observed::Writer);
    };
    let command_matches = match translator.mode {
        TranslatorMode::Prefixed => {
            !candidate.native_command
                && candidate.translated_prefix == Some(translator.path.as_slice())
        }
        TranslatorMode::PreservesArgv0 => candidate.native_command,
    };
    if !command_matches
        || candidate.executable.path != translator.path
        || candidate.executable.identity != translator.identity
    {
        return Ok(Observed::Writer);
    }
    let maps = match std::fs::read(process.join("maps")) {
        Ok(maps) => maps,
        Err(error) => return check_vanished(process, &error, "inspect control relay mappings"),
    };
    match validated_executable_maps(&maps, candidate.interpreter, &translator, host)? {
        Some(executable_maps) => Ok(Observed::Valid(TranslatedObservation {
            translator,
            executable_maps,
        })),
        None => Ok(Observed::Writer),
    }
}

enum Observed<T> {
    Valid(T),
    Writer,
    Exited,
}

#[derive(PartialEq, Eq)]
struct Observation {
    started: u64,
    command: Vec<u8>,
    executable: Vec<u8>,
    executable_identity: FileIdentity,
    interpreter: OwnedImage,
    translated: Option<TranslatedObservation>,
}

#[derive(PartialEq, Eq)]
struct TranslatedObservation {
    translator: Translator,
    executable_maps: Vec<MappedImage>,
}

/// Field 22 of `/proc/<pid>/stat`, counted after the parenthesized command.
fn start_time(process: &Path) -> std::io::Result<u64> {
    let stat = std::fs::read(process.join("stat"))?;
    let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "malformed stat");
    let close = stat
        .iter()
        .rposition(|byte| *byte == b')')
        .ok_or_else(malformed)?;
    std::str::from_utf8(&stat[close + 1..])
        .map_err(|_| malformed())?
        .split_ascii_whitespace()
        .nth(19)
        .and_then(|field| field.parse().ok())
        .ok_or_else(malformed)
}

fn read_command(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(16 * 1024)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn vanished(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
#[path = "writer_control_relay_tests.rs"]
mod tests;
