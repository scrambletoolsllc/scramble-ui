use std::collections::BTreeMap;

use serde::Deserialize;

use super::Error;

/// A release's `update.json`: its files for each target.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub app: String,
    pub version: String,
    pub tag: String,
    pub targets: BTreeMap<String, Vec<File>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct File {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// The files one kind of install takes, such as plaa's .deb with its daemons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub files: Vec<File>,
}

impl Manifest {
    /// Reads a manifest whose hex `signature` verifies with the hex Ed25519 `key`.
    pub fn verified(bytes: &[u8], signature: &[u8], key: &str) -> Result<Self, Error> {
        let key = hex_decode(key)
            .filter(|key| key.len() == 32)
            .ok_or(Error::Unsigned)?;
        let signature = std::str::from_utf8(signature)
            .ok()
            .and_then(|text| hex_decode(text.trim()))
            .ok_or(Error::Unsigned)?;
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key)
            .verify(bytes, &signature)
            .map_err(|_| Error::Unsigned)?;
        let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
        let sound = manifest.targets.values().all(|files| {
            !files.is_empty()
                && files.iter().all(|file| {
                    plain_name(&file.name)
                        && file.sha256.len() == 64
                        && hex_decode(&file.sha256).is_some()
                })
        });
        if !sound || !plain_name(&manifest.tag) {
            return Err(Error::Malformed);
        }
        Ok(manifest)
    }

    /// The first of `names` the manifest has files for.
    pub fn pick(&self, names: &[String]) -> Option<Target> {
        names.iter().find_map(|name| {
            self.targets.get(name).map(|files| Target {
                name: name.clone(),
                files: files.clone(),
            })
        })
    }
}

/// A file name that stays inside the folder it's saved in.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && name.chars().all(|character| !character.is_control())
}

pub(crate) fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|start| u8::from_str_radix(text.get(start..start + 2)?, 16).ok())
        .collect()
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
