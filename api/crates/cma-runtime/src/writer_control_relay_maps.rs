//! Strict `/proc/*/maps` and auxiliary-vector parsing and executable-inventory
//! validation for `writer_control_relay`.
use super::Host;
use cma_runtime::writer_map_inventory::{
    writer_contains_translator, writer_first_separator, writer_inventory_first,
    writer_library_outcome, writer_perms_field, writer_records_boundary, writer_supervisor_maps,
    writer_translator_inventory, WriterLibraryOutcome,
};
use cma_runtime::writer_map_parser::{
    writer_aux_entry, writer_aux_layout, writer_aux_loader, writer_aux_terminator,
    writer_backing_name, writer_device_projection, writer_library_path, writer_mapping_content,
    writer_mapping_field, writer_mapping_line, writer_mapping_range, writer_number, WriterAuxEntry,
};
pub(super) use cma_runtime::writer_map_rules::writer_root_read_only as root_owned_read_only;
pub(super) use cma_runtime::writer_map_rules::TranslatorMode;
#[cfg(test)]
use cma_runtime::writer_map_rules::{writer_mapping_anonymous, writer_mapping_writable};
use cma_runtime::writer_map_rules::{writer_mapping_executable, MapIdentity};
#[cfg(test)]
use cma_runtime::writer_map_selection::writer_split_choice;
use cma_runtime::writer_map_selection::{
    writer_executable_step, writer_known_cache, WriterMapRow, WriterMapStep,
};
use std::os::unix::fs::MetadataExt;

/// Parse every line of `/proc/<pid>/maps` strictly and verify every executable
/// mapping: the lowest is the pinned read-only interpreter, the translator
/// itself is mapped read-only, and every other executable mapping is that
/// interpreter, translator, a read-only trusted library or kernel page, or an
/// exact unnamed anonymous supervisor code cache.
// formal: core — Apply the exact pinned interpreter, mapped row and library observations and require the translator to be present. | writer_map_inventory::writer_contains_translator
pub(super) fn validated_executable_maps(
    maps: &[u8],
    interpreter: Image<'_>,
    translator: &Translator,
    host: &impl Host,
) -> Result<Option<Vec<MappedImage>>, String> {
    let Some(parsed) = parse_maps(maps) else {
        return Ok(None);
    };
    let own = (&translator.path[..], translator.identity.coordinates());
    let executable: Vec<MappedImage> = parsed.into_iter().filter(MappedImage::executable).collect();
    if !writer_inventory_first(
        executable.first().map(MappedImage::observed),
        interpreter.observed(),
    ) {
        return Ok(None);
    }
    let remainder = &executable[1..];
    let observed: Vec<_> = remainder.iter().map(MappedImage::observed).collect();
    for (image, row) in remainder.iter().zip(observed.iter().copied()) {
        match writer_executable_step(row, interpreter.observed(), own) {
            WriterMapStep::Translator | WriterMapStep::Retain => {}
            WriterMapStep::InspectLibrary => {
                match writer_library_outcome(host.trusted_library(&image.path, image.identity)) {
                    WriterLibraryOutcome::Retain => {}
                    WriterLibraryOutcome::Refuse => return Ok(None),
                    WriterLibraryOutcome::Error(error) => return Err(error),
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
    Ok(writer_contains_translator(&observed, own).then_some(executable))
}

/// Discover the supervisor's binfmt_misc translator from `/proc/self/maps`.
/// Reject any malformed mapping record before classification.
// formal: core — Apply the checked malformed-maps result and the supervisor translator selection. | writer_map_inventory::writer_supervisor_maps
pub(super) fn binfmt_translator(
    maps: &[u8],
    own: Image<'_>,
    loader_base: Option<u64>,
    supervisor_argv0: Option<&[u8]>,
) -> Result<Option<Translator>, String> {
    let parsed = writer_supervisor_maps(parse_maps(maps)).map_err(str::to_owned)?;
    Ok(classify_translator(
        &parsed,
        own,
        loader_base,
        supervisor_argv0,
    ))
}

// formal: core — Apply the exact translator path, identity, base, mode and ordered cache inventory. | writer_map_inventory::writer_translator_inventory
fn classify_translator(
    parsed: &[MappedImage],
    own: Image<'_>,
    loader_base: Option<u64>,
    supervisor_argv0: Option<&[u8]>,
) -> Option<Translator> {
    let observed: Vec<_> = parsed.iter().map(MappedImage::observed).collect();
    writer_translator_inventory(&observed, own.observed(), loader_base, supervisor_argv0).map(
        |selected| Translator {
            path: selected.path.to_vec(),
            identity: FileIdentity {
                device: (selected.identity.0, selected.identity.1),
                inode: selected.identity.2,
            },
            base: selected.base,
            code_caches: selected.ranges,
            mode: selected.mode,
        },
    )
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
        &observed,
        first.observed(),
        own.observed(),
        loader.map(FileIdentity::coordinates),
        supervisor_argv0,
    )?;
    Some(Image {
        path: &parsed[index].path,
        identity: own.identity,
    })
}

/// The `AT_BASE` entry of an auxiliary vector: the dynamic loader's address.
// formal: core — Read complete native-width words and apply the checked loader entry and terminator dispositions. | writer_map_parser::writer_aux_entry
pub(super) fn loader_base(auxv: &[u8]) -> Result<Option<u64>, String> {
    const WIDTH: usize = std::mem::size_of::<usize>();
    let malformed = || "malformed supervisor auxiliary vector".to_owned();
    const PAIR: usize = 2 * WIDTH;
    if !writer_aux_layout(auxv.len(), PAIR) {
        return Err(malformed());
    }
    let mut pairs = auxv.chunks_exact(PAIR);
    let terminator = pairs.next_back().ok_or_else(malformed)?;
    if !writer_aux_terminator(terminator) {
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
        match writer_aux_entry(word(key)?, base) {
            WriterAuxEntry::Refuse => return Err(malformed()),
            WriterAuxEntry::ReadLoader => base = Some(word(value)? as u64),
            WriterAuxEntry::Keep => {}
        }
    }
    Ok(writer_aux_loader(base))
}

// formal: core — Apply the checked path and library basename rules. | writer_map_parser::writer_library_path
pub(super) fn library_path(path: &[u8]) -> bool {
    writer_library_path(path)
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
    // formal: no decision — Borrow the selected path and carry the retained file identity.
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

    // formal: core — Apply the checked mapping line, field, numeric, range and name rules. | writer_map_parser::writer_mapping_field
    pub(super) fn parse(line: &[u8]) -> Option<Self> {
        if !writer_mapping_line(line) {
            return None;
        }
        let mut rest = line;
        let mut field = || {
            let (start, end) = writer_mapping_field(rest)?;
            let value = &rest[start..end];
            rest = &rest[end..];
            Some(value)
        };
        let range = field()?;
        let separator = writer_first_separator(range, b'-')?;
        let start = hex_u64(&range[..separator])?;
        let end = hex_u64(&range[separator + 1..])?;
        if !writer_mapping_range(start, end) {
            return None;
        }
        let perms = writer_perms_field(field()?)?;
        let offset = hex_u64(field()?)?;
        let device = field()?;
        let separator = writer_first_separator(device, b':')?;
        let device = (
            hex_u64(&device[..separator])?,
            hex_u64(&device[separator + 1..])?,
        );
        let inode = dec_u64(field()?)?;
        let path = &rest[writer_mapping_content(rest)..];
        if !writer_backing_name(inode, path) {
            return None;
        }
        Some(Self {
            start,
            end,
            perms,
            offset,
            identity: FileIdentity { device, inode },
            path: path.to_vec(),
        })
    }
}

// formal: core — Apply the checked mapping input boundary and parse every newline-delimited row in order. | writer_map_inventory::writer_records_boundary
pub(super) fn parse_maps(maps: &[u8]) -> Option<Vec<MappedImage>> {
    let Some(end) = writer_records_boundary(maps) else {
        return Some(Vec::new());
    };
    maps[..end]
        .split(|byte| *byte == b'\n')
        .map(MappedImage::parse)
        .collect()
}

// formal: core — Apply the checked ASCII hexadecimal decoder. | writer_map_parser::writer_number
fn hex_u64(value: &[u8]) -> Option<u64> {
    writer_number(value, true)
}

// formal: core — Apply the checked ASCII decimal decoder. | writer_map_parser::writer_number
fn dec_u64(value: &[u8]) -> Option<u64> {
    writer_number(value, false)
}

/// Split a Linux `st_dev` into the major and minor numbers that maps prints.
// formal: core — Apply the checked projection to the raw device ID. | writer_map_parser::writer_device_projection
pub(super) fn device_numbers(device: u64) -> (u64, u64) {
    writer_device_projection(device)
}
