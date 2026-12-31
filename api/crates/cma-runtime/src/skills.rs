use std::io::Cursor;
use std::net::IpAddr;
use std::path::Path;

use futures_util::StreamExt as _;
use sha2::{Digest, Sha256};

use cma_runtime::skill_archive::{
    archive_advertised, archive_append, archive_entry, archive_route, archive_status, cache_parent,
    cache_readable, cache_target, cache_unchanged, central_entries, checksum_text, entry_name,
    expanded_length, proxy_origin, ProxyAddress,
};
use cma_runtime::skill_destination::stage_absent;
use cma_runtime::skill_limits::archive_mode;
use cma_runtime_wire::agent::AgentSkill;

use crate::agent_skill_install::file_fault;
use crate::command::hex;
use crate::failure::{Result, RuntimeError};
use crate::paths::{safe_component, safe_relative};

const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 4_096;

// formal: core — Check the wire archive, directory and file observations before comparing all cached bytes. | skill_archive::cache_unchanged
pub(crate) fn cache_archive(
    config: &crate::config::RuntimeConfig,
    archive: &cma_runtime_wire::agent::SkillArchive,
) -> Result<()> {
    archive.validate().map_err(|_| {
        RuntimeError::rejected(
            "skill_checksum_mismatch",
            "cached skill size or digest is invalid",
        )
    })?;
    let root = config.state_root.join("warm-skills");
    crate::fs_durability::create_dir_all(&root).map_err(extract_io("create warm skill cache"))?;
    let metadata = std::fs::symlink_metadata(&root)
        .ok()
        .map(|entry| (entry.is_dir(), entry.is_symlink()));
    if !cache_parent(metadata) {
        return Err(RuntimeError::rejected(
            "skill_cache_invalid",
            "skill cache must be a real directory",
        ));
    }
    let destination = root.join(&archive.sha256);
    if let Ok(entry) = std::fs::symlink_metadata(&destination) {
        if !cache_target(entry.is_file(), entry.is_symlink()) {
            return Err(RuntimeError::rejected(
                "skill_cache_invalid",
                "skill cache entry must be a regular file",
            ));
        }
        if cache_unchanged(std::fs::read(&destination).ok().as_deref(), &archive.bytes) {
            return Ok(());
        }
    }
    // Control operations are serialized. Interrupted writes are replaced only
    // after the entire content-addressed request has passed checksum validation.
    crate::fs_durability::write(&destination, &archive.bytes)
        .map_err(extract_io("cache public skill archive"))
}

// formal: core — Preserve the exact cache checksum spelling and permit download only for a missing cache file. | skill_archive::cache_readable
pub(crate) async fn install_prepared(
    config: &crate::config::RuntimeConfig,
    client: &reqwest::Client,
    skill: &AgentSkill,
    destination: &Path,
) -> Result<()> {
    require_sha256(&skill.archive_sha256)?;
    let path = config
        .state_root
        .join("warm-skills")
        .join(&skill.archive_sha256);
    match std::fs::symlink_metadata(&path) {
        Err(error) if stage_absent(file_fault(&error)) => {
            install(client, config.nyxid_url.as_deref(), skill, destination).await
        }
        Ok(entry) if cache_readable(entry.is_file(), entry.is_symlink(), entry.len()) => {
            let bytes = std::fs::read(path).map_err(extract_io("read cached skill archive"))?;
            let actual = hex(&Sha256::digest(&bytes));
            if !cma_runtime::enforcement::exact_bytes(
                actual.as_bytes(),
                skill.archive_sha256.as_bytes(),
            ) {
                return Err(RuntimeError::rejected(
                    "skill_checksum_mismatch",
                    "cached public skill changed",
                ));
            }
            let destination = destination.to_owned();
            tokio::task::spawn_blocking(move || extract(&bytes, &destination))
                .await
                .map_err(|_| {
                    RuntimeError::unavailable(
                        "skill_extract_failed",
                        "cached skill extraction failed",
                    )
                })?
        }
        _ => Err(RuntimeError::rejected(
            "skill_cache_invalid",
            "cached skill entry is not usable",
        )),
    }
}

// formal: core — Compare the lowercase observed checksum with every ASCII-folded request byte before extraction. | enforcement::exact_bytes
pub(crate) async fn install(
    client: &reqwest::Client,
    nyxid_url: Option<&str>,
    skill: &AgentSkill,
    destination: &Path,
) -> Result<()> {
    safe_component(&skill.id, "skill id")?;
    require_sha256(&skill.archive_sha256)?;
    let base = nyxid_url.ok_or_else(|| {
        RuntimeError::unavailable(
            "skill_unavailable",
            format!(
                "skill {} cannot be fetched without the NyxID loopback proxy",
                skill.id
            ),
        )
    })?;
    let target = proxied_url(base, &skill.source_url)?;
    let archive = download(client, target, &skill.id).await?;
    let actual = hex(&Sha256::digest(&archive));
    // The formatter produces lowercase. Downloaded checksums historically allow both cases.
    if !cma_runtime::enforcement::exact_bytes(
        actual.as_bytes(),
        skill.archive_sha256.to_ascii_lowercase().as_bytes(),
    ) {
        return Err(RuntimeError::rejected(
            "skill_checksum_mismatch",
            format!("skill {} archive did not match its SHA-256", skill.id),
        ));
    }
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || extract(&archive, &destination))
        .await
        .map_err(|error| {
            RuntimeError::unavailable(
                "skill_extract_failed",
                format!("skill extraction task failed: {error}"),
            )
        })??;
    Ok(())
}

// formal: core — Admit the status and length before consuming a bounded stream one chunk at a time. | skill_archive::archive_append
async fn download(client: &reqwest::Client, url: url::Url, id: &str) -> Result<Vec<u8>> {
    let response = client.get(url).send().await.map_err(|error| {
        RuntimeError::unavailable(
            "skill_unavailable",
            format!("fetch skill {id} through the loopback proxy: {error}"),
        )
    })?;
    if !archive_status(response.status().as_u16()) {
        return Err(RuntimeError::unavailable(
            "skill_unavailable",
            format!(
                "fetch skill {id}: proxy returned HTTP {}",
                response.status()
            ),
        ));
    }
    if !archive_advertised(response.content_length()) {
        return Err(RuntimeError::rejected(
            "skill_archive_too_large",
            format!("skill {id} archive exceeds {MAX_ARCHIVE_BYTES} bytes"),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            RuntimeError::unavailable(
                "skill_unavailable",
                format!("read skill {id} archive: {error}"),
            )
        })?;
        if !archive_append(bytes.len(), chunk.len()) {
            return Err(RuntimeError::rejected(
                "skill_archive_too_large",
                format!("skill {id} archive exceeds {MAX_ARCHIVE_BYTES} bytes"),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

// formal: core — Validate the parsed base and source before forwarding only the checked path and source query. | skill_archive::proxy_origin
fn proxied_url(base: &str, source: &str) -> Result<url::Url> {
    let mut proxy = url::Url::parse(base).map_err(|_| invalid_source())?;
    let address = match proxy
        .host_str()
        .and_then(|host| host.parse::<IpAddr>().ok())
    {
        Some(IpAddr::V4(ip)) => ProxyAddress::V4(u32::from(ip)),
        Some(IpAddr::V6(ip)) => ProxyAddress::V6(u128::from(ip)),
        None => ProxyAddress::Unparsed,
    };
    if !proxy_origin(
        proxy.scheme(),
        address,
        proxy.username(),
        proxy.password(),
        proxy.query(),
        proxy.fragment(),
    ) {
        return Err(RuntimeError::rejected(
            "skill_proxy_invalid",
            "NYXID_URL must be an uncredentialed HTTP loopback URL",
        ));
    }
    let source = url::Url::parse(source)
        .or_else(|_| proxy.join(source))
        .map_err(|_| invalid_source())?;
    let path = source.path();
    if cma_runtime::proxy_path::unsafe_path(path) || source.fragment().is_some() {
        return Err(invalid_source());
    }
    const PREFIX: &str = "/api/v1/proxy/s/ornn-api/";
    let path = if archive_route(path.as_bytes(), PREFIX.as_bytes()) {
        path.to_string()
    } else {
        format!("{PREFIX}{}", path.trim_start_matches('/'))
    };
    proxy.set_path(&path);
    proxy.set_query(source.query());
    Ok(proxy)
}

fn extract(bytes: &[u8], destination: &Path) -> Result<()> {
    crate::fs_durability::create_dir(destination).map_err(extract_io("create skill directory"))?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| {
        RuntimeError::rejected("skill_archive_invalid", format!("open skill ZIP: {error}"))
    })?;
    if !central_entries(archive.len()) {
        return Err(RuntimeError::rejected(
            "skill_archive_invalid",
            format!("skill ZIP contains more than {MAX_ENTRIES} entries"),
        ));
    }
    let mut expanded = 0_u64;
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| {
            RuntimeError::rejected("skill_archive_invalid", format!("read skill ZIP: {error}"))
        })?;
        if !archive_entry(entry.is_symlink()) {
            return Err(RuntimeError::rejected(
                "skill_archive_invalid",
                "skill ZIP contains a symbolic link",
            ));
        }
        let enclosed = entry.enclosed_name().ok_or_else(|| {
            RuntimeError::rejected("skill_archive_invalid", "skill ZIP path escapes its root")
        })?;
        if !entry_name(enclosed.as_os_str().len()) {
            continue;
        }
        let relative = safe_relative(
            enclosed.to_str().ok_or_else(|| {
                RuntimeError::rejected("skill_archive_invalid", "skill ZIP path is not UTF-8")
            })?,
            "skill ZIP entry",
        )?;
        if !seen.insert(relative.clone()) {
            return Err(RuntimeError::rejected(
                "skill_archive_invalid",
                "skill ZIP contains duplicate paths",
            ));
        }
        let path = destination.join(relative);
        if entry.is_dir() {
            crate::fs_durability::create_dir_all(&path)
                .map_err(extract_io("create skill subdirectory"))?;
            continue;
        }
        expanded = expanded_length(expanded, entry.size()).ok_or_else(expanded_error)?;
        let parent = path.parent().expect("a skill file has a parent");
        crate::fs_durability::create_dir_all(parent)
            .map_err(extract_io("create skill file parent"))?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(extract_io("create skill file"))?;
        std::io::copy(&mut entry, &mut output).map_err(extract_io("extract skill file"))?;
        set_mode(&output, archive_mode(entry.unix_mode().unwrap_or(0o644)))?;
        output.sync_all().map_err(extract_io("sync skill file"))?;
        drop(output);
        crate::fs_durability::sync_parent(&path).map_err(extract_io("sync skill file parent"))?;
    }
    Ok(())
}

// formal: core — Pass the complete UTF-8 representation through the hexadecimal grammar. | skill_archive::checksum_text
fn require_sha256(value: &str) -> Result<()> {
    if checksum_text(value.as_bytes()) {
        Ok(())
    } else {
        Err(RuntimeError::rejected(
            "skill_checksum_invalid",
            "skill archive SHA-256 must contain 64 hexadecimal characters",
        ))
    }
}

#[cfg(unix)]
fn set_mode(file: &std::fs::File, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    file.set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(extract_io("set skill file mode"))
}

#[cfg(not(unix))]
fn set_mode(_file: &std::fs::File, _mode: u32) -> Result<()> {
    Ok(())
}

fn invalid_source() -> RuntimeError {
    RuntimeError::rejected("skill_source_invalid", "skill source URL is invalid")
}

fn expanded_error() -> RuntimeError {
    RuntimeError::rejected(
        "skill_archive_too_large",
        format!("expanded skill exceeds {MAX_EXPANDED_BYTES} bytes"),
    )
}

fn extract_io(operation: &'static str) -> impl FnOnce(std::io::Error) -> RuntimeError + Copy {
    move |error| RuntimeError::unavailable("skill_extract_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
