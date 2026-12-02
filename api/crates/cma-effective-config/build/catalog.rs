//! Canonical identity of the complete checked-in switch catalog.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

pub struct Identity {
    pub version: u16,
    pub digest: String,
}

pub fn read(root: &Path) -> Result<Identity, Box<dyn std::error::Error>> {
    if root.is_symlink() || !root.is_dir() {
        return Err("invalid switch catalog directory".into());
    }
    let mut documents = BTreeMap::new();
    for item in fs::read_dir(root)? {
        let item = item?;
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| "invalid catalog name")?;
        match name.as_str() {
            "index.json" | "schema.json" => {
                documents.insert(name, read_json(&item.path())?);
            }
            "entries" if item.file_type()?.is_dir() => {
                for shard in fs::read_dir(item.path())? {
                    let shard = shard?;
                    let name = shard
                        .file_name()
                        .into_string()
                        .map_err(|_| "invalid shard name")?;
                    if !name.ends_with(".json") {
                        return Err("invalid switch catalog shard".into());
                    }
                    documents.insert(format!("entries/{name}"), read_json(&shard.path())?);
                }
            }
            _ => return Err("unexpected switch catalog input".into()),
        }
    }
    let index = documents.get("index.json").ok_or("missing catalog index")?;
    let version = index["registry_version"]
        .as_u64()
        .and_then(|version| u16::try_from(version).ok())
        .filter(|version| *version > 0)
        .ok_or("unsupported catalog version")?;
    if index["schema_version"] != 1
        || index["entries"] != "entries"
        || !documents.contains_key("schema.json")
        || !documents.keys().any(|key| key.starts_with("entries/"))
    {
        return Err("incomplete or unsupported switch catalog".into());
    }
    // Include every catalog document and name, in lexical order. Canonical
    // object ordering removes formatting and property-order differences.
    let bytes = serde_json::to_vec(&("cma-switch-catalog-v1", documents))?;
    Ok(Identity {
        version,
        digest: format!("sha256:{:x}", Sha256::digest(bytes)),
    })
}

fn read_json(path: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    if path.is_symlink() || !path.is_file() || fs::metadata(path)?.len() > 512 * 1024 {
        return Err("invalid switch catalog document".into());
    }
    let mut value: Value = serde_json::from_slice(&fs::read(path)?)?;
    value.sort_all_objects();
    Ok(value)
}
