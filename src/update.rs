//! One-click update, never silent: the app checks a small JSON manifest,
//! tells the user a new version exists, and only downloads/installs after
//! the user clicks Update. The downloaded setup must match the manifest's
//! SHA256 exactly or it is deleted and nothing runs.
//!
//! Hosting: the manifest lives as a GitHub Release asset in the owner's
//! repo, `0xAstrophile/whatsapp-dual`, with the setup `.exe` as another
//! asset of the same release. The default endpoint below can be overridden
//! with the `WHATSAPP_DUAL_UPDATE_URL` env var or `update-config.json` in
//! the data folder (`{"manifest_url": "https://..."}`); an empty override
//! in the config file disables the default only via the env var being set
//! to a different URL. Until the first release is published the check
//! simply reports that no manifest was found yet.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default update manifest: the `update.json` asset of the latest GitHub
/// Release in the owner's repository.
pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/0xAstrophile/whatsapp-dual/releases/latest/download/update.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    /// Direct HTTPS URL of the setup .exe (GitHub Release asset).
    pub url: String,
    /// Lowercase hex SHA256 of the setup file.
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Clone, Debug)]
pub enum CheckResult {
    NotConfigured,
    UpToDate,
    Available(Manifest),
    Error(String),
}

#[derive(Serialize, Deserialize, Default)]
struct UpdateConfig {
    #[serde(default)]
    manifest_url: String,
}

pub fn manifest_url(root: &Path) -> Option<String> {
    if let Ok(url) = std::env::var("WHATSAPP_DUAL_UPDATE_URL") {
        let url = url.trim().to_string();
        if !url.is_empty() {
            return Some(url);
        }
    }
    let cfg: UpdateConfig = std::fs::read(root.join("update-config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let url = cfg.manifest_url.trim().to_string();
    if !url.is_empty() {
        return Some(url);
    }
    Some(DEFAULT_MANIFEST_URL.to_string())
}

pub fn save_manifest_url(root: &Path, url: &str) -> Result<(), String> {
    let cfg = UpdateConfig {
        manifest_url: url.trim().to_string(),
    };
    let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    std::fs::write(root.join("update-config.json"), bytes).map_err(|e| e.to_string())
}

fn url_allowed(url: &str) -> bool {
    // HTTPS everywhere; plain HTTP only for a local test server.
    url.starts_with("https://")
        || url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost")
}

/// Compares `0.2.8-dual.2`-style versions numerically.
pub fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    version_key(candidate) > version_key(current)
}

pub fn check(root: &Path) -> CheckResult {
    let Some(url) = manifest_url(root) else {
        return CheckResult::NotConfigured;
    };
    if !url_allowed(&url) {
        return CheckResult::Error(format!("URL manifest update harus HTTPS: {url}"));
    }
    let body = match ureq::get(&url)
        .header("User-Agent", "WhatsApp-Dual-Updater")
        .call()
    {
        Ok(mut resp) => match resp.body_mut().read_to_string() {
            Ok(s) => s,
            Err(e) => return CheckResult::Error(format!("gagal membaca manifest update: {e}")),
        },
        Err(e) => return CheckResult::Error(format!("gagal cek update: {e}")),
    };
    let manifest: Manifest = match serde_json::from_str(&body) {
        Ok(m) => m,
        Err(e) => return CheckResult::Error(format!("manifest update tidak valid: {e}")),
    };
    if !url_allowed(&manifest.url) {
        return CheckResult::Error("URL setup di manifest harus HTTPS".into());
    }
    if manifest.sha256.len() != 64 || !manifest.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return CheckResult::Error("SHA256 di manifest tidak valid".into());
    }
    if is_newer(&manifest.version, CURRENT_VERSION) {
        CheckResult::Available(manifest)
    } else {
        CheckResult::UpToDate
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Downloads the setup to a temp file and verifies its SHA256. On any
/// mismatch the file is deleted and an error returned; the installer is
/// never launched from here.
pub fn download_verified(manifest: &Manifest) -> Result<PathBuf, String> {
    use std::io::Read;
    let mut resp = ureq::get(&manifest.url)
        .header("User-Agent", "WhatsApp-Dual-Updater")
        .call()
        .map_err(|e| format!("download update gagal: {e}"))?;
    let mut bytes = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(200 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("download update gagal: {e}"))?;
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(&manifest.sha256) {
        return Err(format!(
            "SHA256 update tidak cocok (manifest {}, file {}); update dibatalkan, tidak ada yang dijalankan",
            manifest.sha256, actual
        ));
    }
    let dir = std::env::temp_dir().join("whatsapp-dual-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!(
        "WhatsApp-Dual-Setup-{}.exe",
        manifest.version.replace(['/', '\\'], "-")
    ));
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Launches the verified installer. It installs over the current copy and
/// does not touch `%APPDATA%\whatsapp-rs`, so accounts/chats survive.
pub fn launch_installer(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("gagal menjalankan installer update: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_dual_suffix() {
        assert!(is_newer("0.2.8-dual.2", "0.2.8-dual.1"));
        assert!(is_newer("0.2.9-dual.1", "0.2.8-dual.9"));
        assert!(!is_newer("0.2.8-dual.1", "0.2.8-dual.1"));
        assert!(!is_newer("0.2.8-dual.1", "0.2.8-dual.2"));
    }

    #[test]
    fn sha256_known() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn default_manifest_points_at_owner_repo() {
        assert_eq!(
            DEFAULT_MANIFEST_URL,
            "https://github.com/0xAstrophile/whatsapp-dual/releases/latest/download/update.json"
        );
        let dir =
            std::env::temp_dir().join(format!("whatsapp-dual-update-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        if std::env::var_os("WHATSAPP_DUAL_UPDATE_URL").is_none() {
            assert_eq!(manifest_url(&dir).as_deref(), Some(DEFAULT_MANIFEST_URL));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
