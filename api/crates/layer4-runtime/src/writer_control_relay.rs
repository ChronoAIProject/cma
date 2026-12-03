//! A fixed isolated control relay performs only stdio/socket I/O. Unknown
//! Python processes, altered argv and a different interpreter remain writers.
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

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
    /// Runs after the exemption decision and before revalidation.
    fn before_revalidation(&self) {}
}

#[cfg(target_os = "linux")]
struct LiveHost;

#[cfg(target_os = "linux")]
impl Host for LiveHost {
    fn translator(&self) -> Result<Option<Translator>, String> {
        // A translator reports the guest program for `/proc/self/exe` but
        // still appears as a mapping of its own in `/proc/self/maps`.
        let Ok(own) = std::fs::read_link("/proc/self/exe").and_then(std::fs::metadata) else {
            return Ok(None);
        };
        let maps = std::fs::read("/proc/self/maps")
            .map_err(|error| format!("inspect supervisor mappings: {error}"))?;
        let auxv = std::fs::read("/proc/self/auxv")
            .map_err(|error| format!("inspect supervisor auxiliary vector: {error}"))?;
        Ok(binfmt_translator(
            &maps,
            FileIdentity::of(&own),
            loader_base(&auxv),
        ))
    }

    fn trusted_library(&self, path: &[u8], identity: FileIdentity) -> Result<bool, String> {
        if !library_path(path) {
            return Ok(false);
        }
        match std::fs::metadata(std::ffi::OsStr::from_bytes(path)) {
            Ok(file) => Ok(FileIdentity::of(&file) == identity
                && root_owned_read_only(file.uid(), file.mode())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("inspect mapped library: {error}")),
        }
    }
}

fn inspect(process: &Path, host: &impl Host) -> Result<bool, String> {
    let started = match start_time(process) {
        Ok(started) => started,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("inspect potential control relay start: {error}")),
    };
    let first = match read_command(&process.join("cmdline")) {
        Ok(command) => command,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("inspect potential control relay: {error}")),
    };
    let native = layer3_adapter::runtime_control_relay::matches_command_line(&first);
    if !native && translated_command(&first).is_none() {
        return Ok(false);
    }
    let executable = match std::fs::read_link(process.join("exe")) {
        Ok(executable) => executable,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("inspect control relay executable: {error}")),
    };
    let expected = std::fs::canonicalize(layer3_adapter::runtime_control_relay::PROGRAM)
        .map_err(|error| format!("inspect pinned control relay interpreter: {error}"))?;
    let exempt = if native {
        executable == expected
    } else {
        runs_translated_interpreter(process, &first, &executable, &expected, host)?
    };
    if !exempt {
        return Ok(false);
    }
    host.before_revalidation();
    let last = match read_command(&process.join("cmdline")) {
        Ok(last) => last,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("revalidate control relay command: {error}")),
    };
    // A reused PID has a different start time.
    let ended = match start_time(process) {
        Ok(ended) => ended,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("revalidate control relay start: {error}")),
    };
    Ok(last == first && ended == started)
}

/// binfmt_misc without the preserve-argv0 flag prefixes the translator path
/// to the guest argv. Returns that one prefix when the rest is the exact relay.
fn translated_command(command: &[u8]) -> Option<&[u8]> {
    let end = command.iter().position(|byte| *byte == 0)?;
    let (translator, rest) = (&command[..end], &command[end + 1..]);
    (!translator.is_empty() && layer3_adapter::runtime_control_relay::matches_command_line(rest))
        .then_some(translator)
}

/// Accept a translated relay only when it runs under the supervisor's own
/// translator and executes only the pinned interpreter and trusted libraries.
fn runs_translated_interpreter(
    process: &Path,
    command: &[u8],
    executable: &Path,
    expected: &Path,
    host: &impl Host,
) -> Result<bool, String> {
    let Some(prefix) = translated_command(command) else {
        return Ok(false);
    };
    let Some(translator) = host.translator()? else {
        return Ok(false);
    };
    if prefix != translator.path || executable.as_os_str().as_bytes() != translator.path {
        return Ok(false);
    }
    let running = match std::fs::metadata(process.join("exe")) {
        Ok(running) => FileIdentity::of(&running),
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => {
            return Err(format!(
                "inspect control relay executable identity: {error}"
            ))
        }
    };
    if running != translator.identity {
        return Ok(false);
    }
    let pinned = std::fs::metadata(expected)
        .map_err(|error| format!("inspect pinned control relay interpreter: {error}"))?;
    let maps = match std::fs::read(process.join("maps")) {
        Ok(maps) => maps,
        Err(error) if vanished(&error) => return Ok(true),
        Err(error) => return Err(format!("inspect control relay mappings: {error}")),
    };
    let interpreter = Image {
        path: expected.as_os_str().as_bytes(),
        identity: FileIdentity::of(&pinned),
    };
    executes_only(&maps, interpreter, &translator, host)
}

/// Every executable mapping is accounted for. The lowest is the guest
/// program. Each other one is that program, the translator, a trusted library,
/// the kernel's own code page, or unnamed anonymous memory at exactly the range
/// of a code cache the translator also maps in the supervisor. Any other
/// executable memory, including anonymous memory at any other address or size,
/// named regions and deleted or memfd files, keeps the process a writer.
fn executes_only(
    maps: &[u8],
    interpreter: Image<'_>,
    translator: &Translator,
    host: &impl Host,
) -> Result<bool, String> {
    let own = Image {
        path: &translator.path,
        identity: translator.identity,
    };
    let mut images = mapped_images(maps).filter(|image| image.executable);
    let Some(first) = images.next() else {
        return Ok(false);
    };
    if !interpreter.is(&first) {
        return Ok(false);
    }
    for image in images {
        let accounted = interpreter.is(&image)
            || own.is(&image)
            || image.kernel_page()
            || (image.anonymous() && translator.code_caches.contains(&(image.start, image.end)))
            || (image.is_file()
                && !image.path.ends_with(b" (deleted)")
                && host.trusted_library(&image.path, image.identity)?);
        if !accounted {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The one file-backed executable mapping in the supervisor's own maps that
/// is neither its program, its dynamic loader nor a shared object, with the
/// lowest address at which that file is mapped and the supervisor's own
/// unnamed anonymous executable regions above it: the translator's code caches.
fn binfmt_translator(
    maps: &[u8],
    own: FileIdentity,
    loader_base: Option<u64>,
) -> Option<Translator> {
    let loader = loader_base.and_then(|base| {
        mapped_images(maps)
            .find(|image| image.start == base && image.is_file())
            .map(|image| image.identity)
    });
    let mut found: Option<Translator> = None;
    for image in mapped_images(maps).filter(|image| image.executable && image.is_file()) {
        if image.identity == own || Some(image.identity) == loader || contains(&image.path, b".so")
        {
            continue;
        }
        match &found {
            None => {
                found = Some(Translator {
                    path: image.path,
                    identity: image.identity,
                    base: 0,
                    code_caches: Vec::new(),
                })
            }
            Some(known) if known.path == image.path && known.identity == image.identity => {}
            Some(_) => return None,
        }
    }
    let mut found = found?;
    found.base = mapped_images(maps)
        .filter(|image| image.path == found.path && image.identity == found.identity)
        .map(|image| image.start)
        .min()?;
    found.code_caches = mapped_images(maps)
        .filter(|image| image.executable && image.anonymous() && image.start >= found.base)
        .map(|image| (image.start, image.end))
        .collect();
    Some(found)
}

/// The `AT_BASE` entry of an auxiliary vector: the dynamic loader's address.
fn loader_base(auxv: &[u8]) -> Option<u64> {
    const AT_BASE: usize = 7;
    let width = std::mem::size_of::<usize>();
    let word = |bytes: &[u8]| bytes.try_into().ok().map(usize::from_ne_bytes);
    auxv.chunks_exact(2 * width)
        .find_map(|pair| {
            let (key, value) = pair.split_at(width);
            (word(key)? == AT_BASE).then(|| word(value)).flatten()
        })
        .and_then(|base| u64::try_from(base).ok())
        .filter(|base| *base != 0)
}

fn library_path(path: &[u8]) -> bool {
    let name = path.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
    (path.starts_with(b"/lib/") || path.starts_with(b"/usr/lib/"))
        && !contains(path, b"/../")
        && !contains(path, b"/./")
        && name.len() > 3
        && (name.ends_with(b".so") || contains(name, b".so."))
}

fn root_owned_read_only(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Translator {
    path: Vec<u8>,
    identity: FileIdentity,
    /// The lowest address of the translator in the supervisor's own maps.
    base: u64,
    /// Exact `[start, end)` of each unnamed anonymous executable region the
    /// supervisor maps at or above `base`.
    code_caches: Vec<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    device: (u64, u64),
    inode: u64,
}

impl FileIdentity {
    fn of(file: &std::fs::Metadata) -> Self {
        Self {
            device: device_numbers(file.dev()),
            inode: file.ino(),
        }
    }
}

/// An exact file: its canonical path and identity.
#[derive(Clone, Copy)]
struct Image<'a> {
    path: &'a [u8],
    identity: FileIdentity,
}

impl Image<'_> {
    fn is(&self, mapped: &MappedImage) -> bool {
        mapped.path == self.path && mapped.identity == self.identity
    }
}

/// One `/proc/<pid>/maps` line: range, perms, offset, dev, inode, path.
struct MappedImage {
    start: u64,
    end: u64,
    executable: bool,
    identity: FileIdentity,
    path: Vec<u8>,
}

impl MappedImage {
    fn is_file(&self) -> bool {
        self.identity.inode != 0
    }

    fn unbacked(&self) -> bool {
        self.identity.device == (0, 0) && self.identity.inode == 0
    }

    /// Unnamed anonymous memory.
    fn anonymous(&self) -> bool {
        self.unbacked() && self.path.is_empty()
    }

    /// The kernel's own code page.
    fn kernel_page(&self) -> bool {
        self.unbacked() && (self.path == b"[vdso]" || self.path == b"[vsyscall]")
    }

    fn parse(line: &[u8]) -> Option<Self> {
        let mut rest = line;
        let mut field = || {
            let start = rest.iter().position(|byte| *byte != b' ')?;
            let trimmed = &rest[start..];
            let end = trimmed
                .iter()
                .position(|byte| *byte == b' ')
                .unwrap_or(trimmed.len());
            let (value, tail) = trimmed.split_at(end);
            rest = tail;
            Some(value)
        };
        let (start, end) = std::str::from_utf8(field()?).ok()?.split_once('-')?;
        let perms = field()?;
        let _offset = field()?;
        let (major, minor) = std::str::from_utf8(field()?).ok()?.split_once(':')?;
        let inode = std::str::from_utf8(field()?).ok()?.parse().ok()?;
        let path_start = rest
            .iter()
            .position(|byte| *byte != b' ')
            .unwrap_or(rest.len());
        Some(Self {
            start: u64::from_str_radix(start, 16).ok()?,
            end: u64::from_str_radix(end, 16).ok()?,
            executable: perms.get(2) == Some(&b'x'),
            identity: FileIdentity {
                device: (
                    u64::from_str_radix(major, 16).ok()?,
                    u64::from_str_radix(minor, 16).ok()?,
                ),
                inode,
            },
            path: rest[path_start..].to_vec(),
        })
    }
}

fn mapped_images(maps: &[u8]) -> impl Iterator<Item = MappedImage> + '_ {
    maps.split(|byte| *byte == b'\n')
        .filter_map(MappedImage::parse)
}

/// Split a Linux `st_dev` into the major and minor numbers that maps prints.
fn device_numbers(device: u64) -> (u64, u64) {
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & !0xff);
    (major, minor)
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
