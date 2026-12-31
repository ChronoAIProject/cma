//! Strict `/proc/*/maps` and auxiliary-vector parsing and executable-inventory
//! validation for `writer_control_relay`.
use super::Host;
pub(super) use cma_runtime::writer_map_rules::writer_root_read_only as root_owned_read_only;
pub(super) use cma_runtime::writer_map_rules::TranslatorMode;
use cma_runtime::writer_map_rules::{
    writer_argv_mode, writer_cache_mapping, writer_mapping_executable, writer_translator_base,
    MapIdentity, WriterArgvMode,
};
#[cfg(test)]
use cma_runtime::writer_map_rules::{writer_mapping_anonymous, writer_mapping_writable};
use cma_runtime::writer_map_selection::{
    writer_executable_layout, writer_executable_step, writer_first_executable, writer_first_loader,
    writer_known_cache, writer_least_base, writer_ocf_image, writer_pinned_first,
    writer_prefixed_image, writer_split_choice, WriterExecutableLayout, WriterMapRow, WriterMapStep,
};
use std::os::unix::fs::MetadataExt;

/// Parse every line of `/proc/<pid>/maps` strictly and verify every executable
/// mapping: the lowest is the pinned read-only interpreter, the translator
/// itself is mapped read-only, and every other executable mapping is that
/// interpreter, translator, a read-only trusted library or kernel page, or an
/// exact unnamed anonymous supervisor code cache.
pub(super) fn validated_executable_maps(
    maps: &[u8],
    interpreter: Image<'_>,
    translator: &Translator,
    host: &impl Host,
) -> Result<Option<Vec<MappedImage>>, String> {
    let Some(parsed) = parse_maps(maps) else {
        return Ok(None);
    };
    let own = Image {
        path: &translator.path,
        identity: translator.identity,
    };
    let executable: Vec<MappedImage> = parsed.into_iter().filter(MappedImage::executable).collect();
    let Some(first) = executable.first() else {
        return Ok(None);
    };
    if !writer_pinned_first(first.observed(), interpreter.observed()) {
        return Ok(None);
    }
    let mut saw_translator = false;
    for image in &executable[1..] {
        match writer_executable_step(image.observed(), interpreter.observed(), own.observed()) {
            WriterMapStep::Translator => saw_translator = true,
            WriterMapStep::Retain => {}
            WriterMapStep::InspectLibrary => {
                if !host.trusted_library(&image.path, image.identity)? {
                    return Ok(None);
                }
            }
            WriterMapStep::CheckCache => {
                if !writer_known_cache(&translator.code_caches, image.start, image.end) {
                    return Ok(None);
                }
            }
            WriterMapStep::Refuse => return Ok(None),
        }
    }
    Ok(saw_translator.then_some(executable))
}

/// Discover the supervisor's binfmt_misc translator from `/proc/self/maps`.
/// Reject any malformed mapping record before classification.
pub(super) fn binfmt_translator(
    maps: &[u8],
    own: Image<'_>,
    loader_base: Option<u64>,
    supervisor_argv0: Option<&[u8]>,
) -> Result<Option<Translator>, String> {
    let parsed = parse_maps(maps).ok_or_else(|| "malformed supervisor mappings".to_owned())?;
    Ok(classify_translator(
        &parsed,
        own,
        loader_base,
        supervisor_argv0,
    ))
}

fn classify_translator(
    parsed: &[MappedImage],
    own: Image<'_>,
    loader_base: Option<u64>,
    supervisor_argv0: Option<&[u8]>,
) -> Option<Translator> {
    let observed: Vec<_> = parsed.iter().map(MappedImage::observed).collect();
    let loader = loader_base.and_then(|base| {
        writer_first_loader(&observed, base).map(|index| observed[index].identity)
    });
    let first = writer_first_executable(&observed).map(|index| observed[index])?;
    let layout = writer_executable_layout(Some(first), own.identity.coordinates());
    let (path, identity, mode) = match layout {
        WriterExecutableLayout::Refuse => return None,
        WriterExecutableLayout::OwnFirst => {
            let index = writer_prefixed_image(&observed, own.identity.coordinates(), loader)?;
            let candidate = observed[index];
            let mode = match writer_argv_mode(
                supervisor_argv0,
                own.observed(),
                (first.path, first.identity),
                candidate.path,
            ) {
                WriterArgvMode::Prefixed => TranslatorMode::Prefixed,
                WriterArgvMode::InspectOcf => {
                    if !writer_ocf_image(
                        &observed,
                        first,
                        (candidate.path, candidate.identity),
                        loader,
                    ) {
                        return None;
                    }
                    TranslatorMode::PreservesArgv0
                }
                WriterArgvMode::Refuse => return None,
            };
            (candidate.path, parsed[index].identity, mode)
        }
        WriterExecutableLayout::InterpreterFirst => {
            let selected = if writer_ocf_image(&observed, first, own.observed(), loader) {
                own
            } else {
                let index = writer_split_choice(
                    &observed, first, own.observed(), loader, supervisor_argv0,
                )?;
                let candidate = observed[index];
                if !writer_ocf_image(
                    &observed,
                    first,
                    (candidate.path, candidate.identity),
                    loader,
                ) {
                    return None;
                }
                Image { path: candidate.path, identity: own.identity }
            };
            (selected.path, selected.identity, TranslatorMode::PreservesArgv0)
        }
    };
    let base = writer_least_base(&observed, (path, identity.coordinates()))?;
    if !writer_translator_base(mode, first.start, base) {
        return None;
    }
    let code_caches = parsed
        .iter()
        .filter(|image| {
            writer_cache_mapping(
                image.identity.coordinates(),
                image.perms,
                &image.path,
                image.start,
                base,
            )
        })
        .map(|image| (image.start, image.end))
        .collect();
    Some(Translator {
        path: path.to_vec(),
        identity,
        base,
        code_caches,
        mode,
    })
}

// Some binfmt interpreters expose the guest path through readlink and the
// translator identity through stat on the same proc entry.
#[cfg(test)]
pub(super) fn split_executable_image<'a>(
    parsed: &'a [MappedImage],
    first: &MappedImage,
    own: Image<'_>,
    loader: Option<FileIdentity>,
    supervisor_argv0: Option<&[u8]>,
) -> Option<Image<'a>> {
    let observed: Vec<_> = parsed.iter().map(MappedImage::observed).collect();
    let index = writer_split_choice(
        &observed, first.observed(), own.observed(), loader.map(FileIdentity::coordinates),
        supervisor_argv0,
    )?;
    Some(Image { path: &parsed[index].path, identity: own.identity })
}

/// The `AT_BASE` entry of an auxiliary vector: the dynamic loader's address.
pub(super) fn loader_base(auxv: &[u8]) -> Result<Option<u64>, String> {
    const AT_NULL: usize = 0;
    const AT_BASE: usize = 7;
    const WIDTH: usize = std::mem::size_of::<usize>();
    let malformed = || "malformed supervisor auxiliary vector".to_owned();
    let mut pairs = auxv.chunks_exact(2 * WIDTH);
    if !pairs.remainder().is_empty() {
        return Err(malformed());
    }
    let terminator = pairs.next_back().ok_or_else(malformed)?;
    if terminator.iter().any(|byte| *byte != 0) {
        return Err(malformed());
    }
    let word = |bytes: &[u8]| {
        bytes
            .try_into()
            .map(usize::from_ne_bytes)
            .map_err(|_| malformed())
    };
    let mut base = None;
    for pair in pairs {
        let (key, value) = pair.split_at(WIDTH);
        match word(key)? {
            AT_NULL => return Err(malformed()),
            AT_BASE if base.is_some() => return Err(malformed()),
            AT_BASE => base = Some(word(value)? as u64),
            _ => {}
        }
    }
    Ok(base.filter(|base| *base != 0))
}

pub(super) fn library_path(path: &[u8]) -> bool {
    let name = path.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
    (path.starts_with(b"/lib/") || path.starts_with(b"/usr/lib/"))
        && !contains(path, b"/../")
        && !contains(path, b"/./")
        && name.len() > 3
        && (name.ends_with(b".so") || contains(name, b".so."))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Translator {
    pub(super) path: Vec<u8>,
    pub(super) identity: FileIdentity,
    pub(super) base: u64,
    pub(super) code_caches: Vec<(u64, u64)>,
    pub(super) mode: TranslatorMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileIdentity {
    pub(super) device: (u64, u64),
    pub(super) inode: u64,
}

impl FileIdentity {
    // formal: no decision — Project the observed device and inode unchanged.
    fn coordinates(self) -> MapIdentity {
        (self.device.0, self.device.1, self.inode)
    }

    pub(super) fn of(file: &std::fs::Metadata) -> Self {
        Self {
            device: device_numbers(file.dev()),
            inode: file.ino(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Image<'a> {
    pub(super) path: &'a [u8],
    pub(super) identity: FileIdentity,
}

impl<'a> Image<'a> {
    // formal: no decision — Project the observed path and file identity.
    fn observed(self) -> (&'a [u8], MapIdentity) {
        (self.path, self.identity.coordinates())
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct OwnedImage {
    pub(super) path: Vec<u8>,
    pub(super) identity: FileIdentity,
}

impl OwnedImage {
    pub(super) fn as_ref(&self) -> Image<'_> {
        Image {
            path: &self.path,
            identity: self.identity,
        }
    }
}

/// One `/proc/<pid>/maps` line: range, 4-byte perms, offset, dev, inode, path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MappedImage {
    pub(super) start: u64,
    pub(super) end: u64,
    pub(super) perms: [u8; 4],
    pub(super) offset: u64,
    pub(super) identity: FileIdentity,
    pub(super) path: Vec<u8>,
}

impl MappedImage {
    // formal: no decision — Borrow the mapping path and carry the observed identity, permissions and range.
    fn observed(&self) -> WriterMapRow<'_> {
        WriterMapRow {
            path: &self.path,
            identity: self.identity.coordinates(),
            perms: self.perms,
            start: self.start,
            end: self.end,
        }
    }

    #[cfg(test)]
    pub(super) fn writable(&self) -> bool {
        writer_mapping_writable(self.perms)
    }

    // formal: core — Read the original execution permission. | writer_map_rules::writer_mapping_executable
    pub(super) fn executable(&self) -> bool {
        writer_mapping_executable(self.perms)
    }

    #[cfg(test)]
    pub(super) fn anonymous(&self) -> bool {
        writer_mapping_anonymous(self.identity.coordinates(), &self.path)
    }

    pub(super) fn parse(line: &[u8]) -> Option<Self> {
        if line.is_empty() || line[0] == b' ' || line.contains(&b'\r') || line.contains(&b'\0') {
            return None;
        }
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
        let (start, end) = (hex_u64(start)?, hex_u64(end)?);
        if start >= end {
            return None;
        }
        let perms: [u8; 4] = field()?.try_into().ok()?;
        if !matches!(perms[0], b'r' | b'-')
            || !matches!(perms[1], b'w' | b'-')
            || !matches!(perms[2], b'x' | b'-')
            || !matches!(perms[3], b'p' | b's')
        {
            return None;
        }
        let offset = hex_u64(std::str::from_utf8(field()?).ok()?)?;
        let (major, minor) = std::str::from_utf8(field()?).ok()?.split_once(':')?;
        let device = (hex_u64(major)?, hex_u64(minor)?);
        let inode = dec_u64(std::str::from_utf8(field()?).ok()?)?;
        let path_start = rest
            .iter()
            .position(|byte| *byte != b' ')
            .unwrap_or(rest.len());
        let path = rest[path_start..].to_vec();
        if inode != 0 && path.is_empty() {
            return None;
        }
        Some(Self {
            start,
            end,
            perms,
            offset,
            identity: FileIdentity { device, inode },
            path,
        })
    }
}

pub(super) fn parse_maps(maps: &[u8]) -> Option<Vec<MappedImage>> {
    let body = maps.strip_suffix(b"\n").unwrap_or(maps);
    if body.is_empty() {
        return Some(Vec::new());
    }
    body.split(|byte| *byte == b'\n')
        .map(MappedImage::parse)
        .collect()
}

fn hex_u64(value: &str) -> Option<u64> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u64::from_str_radix(value, 16).ok())
        .flatten()
}

fn dec_u64(value: &str) -> Option<u64> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

/// Split a Linux `st_dev` into the major and minor numbers that maps prints.
pub(super) fn device_numbers(device: u64) -> (u64, u64) {
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & !0xff);
    (major, minor)
}
