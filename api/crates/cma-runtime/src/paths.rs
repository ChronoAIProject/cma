use std::path::{Component, Path, PathBuf};

use crate::failure::{Result, RuntimeError};

// formal: blocked — Map the checked name rejection into a formatted RuntimeError. | path_component_contract
pub(crate) fn safe_component(value: &str, field: &'static str) -> Result<()> {
    if !cma_runtime::decisions::safe_component(value.as_bytes()) {
        return Err(RuntimeError::rejected(
            "invalid_name",
            format!("{field} must be one safe path component"),
        ));
    }
    Ok(())
}

// formal: blocked — Use std::path::Components and native PathBuf conversion after the checked byte envelope. | relative_path_contract
pub(crate) fn safe_relative(value: &str, field: &'static str) -> Result<PathBuf> {
    if !cma_runtime::decisions::relative_path_bytes(value.as_bytes()) {
        return Err(invalid_path(field));
    }
    let path = Path::new(value);
    if path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || path.to_string_lossy() != value
    {
        return Err(invalid_path(field));
    }
    Ok(path.to_path_buf())
}

// formal: blocked — Read std Unicode whitespace and map the checked Git selector result into RuntimeError. | git_selector_contract
pub(crate) fn validate_selector(value: &str, field: &'static str) -> Result<()> {
    if !cma_runtime::enforcement::valid_git_selector(
        value.as_bytes(),
        value.chars().any(char::is_whitespace),
    ) {
        return Err(RuntimeError::rejected(
            "invalid_git_selector",
            format!("{field} is not a safe Git revision"),
        ));
    }
    Ok(())
}

pub(crate) fn path_is_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
}

pub(crate) fn lexical_target(root: &Path, link: &Path, target: &Path) -> Option<PathBuf> {
    let joined = if target.is_absolute() {
        target.to_path_buf()
    } else {
        link.parent()?.join(target)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
        }
    }
    normalized.starts_with(root).then_some(normalized)
}

fn invalid_path(field: &'static str) -> RuntimeError {
    RuntimeError::rejected(
        "invalid_path",
        format!("{field} must be a normalized relative path"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_and_lexical_links_cannot_escape() {
        assert!(safe_relative("skills/a/SKILL.md", "path").is_ok());
        assert!(safe_relative("../outside", "path").is_err());
        let root = Path::new("/home/cma");
        let link = root.join("agent/home/auth.json");
        assert_eq!(
            lexical_target(root, &link, Path::new("../../provider/auth.json")),
            Some(root.join("provider/auth.json"))
        );
        assert!(lexical_target(root, &link, Path::new("../../../etc/passwd")).is_none());
    }
}
