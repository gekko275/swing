use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunManifest {
    pub run_id: String,
    pub git_commit: String,
    pub dataset_path: String,
    pub dataset_sha256: String,
    pub config_sha256: String,
    pub engine_version: String,
}
pub fn sha256_file(path: impl AsRef<Path>) -> Result<String> {
    let bytes = std::fs::read(path.as_ref())
        .with_context(|| format!("cannot read {}", path.as_ref().display()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
pub fn sha256_text(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub fn write_manifest(path: impl AsRef<Path>, value: &RunManifest) -> Result<()> {
    if let Some(p) = path.as_ref().parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(value)?)?;
    Ok(())
}
pub struct JsonlWriter {
    file: File,
}
impl JsonlWriter {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(p) = path.as_ref().parent() {
            std::fs::create_dir_all(p)?;
        }
        Ok(Self {
            file: OpenOptions::new().create(true).append(true).open(path)?,
        })
    }
    pub fn append<T: Serialize>(&mut self, value: &T) -> Result<()> {
        serde_json::to_writer(&mut self.file, value)?;
        self.file.write_all(b"\n")?;
        self.file.flush()?;
        Ok(())
    }
}
pub fn read_jsonl<T: for<'de> Deserialize<'de>>(path: impl AsRef<Path>) -> Result<Vec<T>> {
    BufReader::new(File::open(path)?)
        .lines()
        .filter(|x| x.as_ref().map(|v| !v.trim().is_empty()).unwrap_or(true))
        .map(|x| Ok(serde_json::from_str(&x?)?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashes_are_deterministic() {
        assert_eq!(sha256_text("x"), sha256_text("x"));
        assert_ne!(sha256_text("x"), sha256_text("y"));
    }
}
