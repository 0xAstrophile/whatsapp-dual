//! At-rest protection for local data, plus portable password-encrypted backup.
//!
//! Design (honest limits):
//! - `accounts.json`, per-account `chats.json` and `settings.json` are stored
//!   only as DPAPI blobs (`<name>.dpapi`) on Windows. They are decrypted in
//!   memory on load and re-encrypted on save, so the plaintext never sits on
//!   disk while the app runs or after it closes.
//! - The protocol library opens the session as a plain SQLite file, so the
//!   session DB must be plaintext *while the app is running*. It is decrypted
//!   at startup and encrypted (DPAPI) again on clean shutdown. A crash or
//!   power loss while running can therefore leave the session DB plaintext
//!   until the next clean exit; the next startup uses it as-is and the next
//!   clean exit seals it again. Nothing is deleted before its replacement is
//!   written and verified.
//! - DPAPI is bound to the Windows user, so a backup that must move to
//!   another laptop is encrypted with a user password instead:
//!   PBKDF2-HMAC-SHA256 (600k iterations) + AES-256-GCM.
//! - On non-Windows (developer builds/tests only) DPAPI does not exist; the
//!   "protected" form is then just a marked copy. That is NOT encryption and
//!   is never used by the shipped Windows build.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub type VResult<T> = Result<T, String>;

fn err<T>(msg: impl Into<String>) -> VResult<T> {
    Err(msg.into())
}

// ---------------------------------------------------------------- DPAPI ----

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    unsafe fn take(out: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe { LocalFree(out.pbData as HLOCAL) };
        bytes
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob(data);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(format!("DPAPI CryptProtectData gagal (error {})", unsafe {
                windows_sys::Win32::Foundation::GetLastError()
            }));
        }
        Ok(unsafe { take(&out) })
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob(data);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(format!(
                "DPAPI CryptUnprotectData gagal (error {}); data mungkin milik user Windows lain atau rusak",
                unsafe { windows_sys::Win32::Foundation::GetLastError() }
            ));
        }
        Ok(unsafe { take(&out) })
    }
}

#[cfg(not(windows))]
mod dpapi {
    // Developer/test fallback only. The shipped build is Windows-only.
    const MARK: &[u8] = b"WADUAL-DEV-NOT-ENCRYPTED\n";
    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = MARK.to_vec();
        out.extend_from_slice(data);
        Ok(out)
    }
    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        data.strip_prefix(MARK)
            .map(|d| d.to_vec())
            .ok_or_else(|| "bukan blob dev".to_string())
    }
}

pub fn protect(data: &[u8]) -> VResult<Vec<u8>> {
    dpapi::protect(data)
}

pub fn unprotect(data: &[u8]) -> VResult<Vec<u8>> {
    dpapi::unprotect(data)
}

// ------------------------------------------------------- secure JSON files ----

pub fn secure_path(plain: &Path) -> PathBuf {
    let mut s = plain.as_os_str().to_os_string();
    s.push(".dpapi");
    PathBuf::from(s)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> VResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp-{}",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp"),
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Windows rename may refuse to replace; tmp is complete already.
            let r = std::fs::copy(&tmp, path)
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&tmp);
            r
        }
    }
}

/// Reads a DPAPI-protected file, falling back to a legacy plaintext file.
/// Decrypt failure is an error (fail closed), never a silent empty default.
pub fn read_secure(plain: &Path) -> VResult<Option<Vec<u8>>> {
    let sealed = secure_path(plain);
    if sealed.exists() {
        let blob = std::fs::read(&sealed).map_err(|e| e.to_string())?;
        return unprotect(&blob).map(Some);
    }
    if plain.exists() {
        return std::fs::read(plain).map(Some).map_err(|e| e.to_string());
    }
    Ok(None)
}

pub fn secure_exists(plain: &Path) -> bool {
    plain.exists() || secure_path(plain).exists()
}

/// Writes `bytes` DPAPI-encrypted next to `plain`, verifies the round-trip,
/// then removes any plaintext copy. On failure the plaintext is left alone.
pub fn write_secure(plain: &Path, bytes: &[u8]) -> VResult<()> {
    let blob = protect(bytes)?;
    // Verify before touching anything on disk.
    if unprotect(&blob)? != bytes {
        return err("verifikasi enkripsi DPAPI gagal; file lama tidak diubah");
    }
    atomic_write(&secure_path(plain), &blob)?;
    if plain.exists() {
        std::fs::remove_file(plain).map_err(|e| {
            format!("data terenkripsi tersimpan, tapi plaintext lama gagal dihapus: {e}")
        })?;
    }
    Ok(())
}

/// One-way migration of a legacy plaintext file to its DPAPI form.
/// A temporary backup is kept until the encrypted copy verifies, then both
/// plaintext copies are removed. Any failure leaves the original intact.
pub fn migrate_file(plain: &Path) -> VResult<bool> {
    if !plain.exists() {
        return Ok(false);
    }
    if secure_path(plain).exists() {
        // Sealed copy already authoritative; a leftover plaintext beside it
        // can only be a crash remnant of an older version. Remove it so the
        // sensitive copy does not linger.
        std::fs::remove_file(plain).map_err(|e| e.to_string())?;
        return Ok(true);
    }
    let bytes = std::fs::read(plain).map_err(|e| e.to_string())?;
    let backup = plain.with_extension(format!(
        "{}.pre-dpapi-{}",
        plain.extension().and_then(|e| e.to_str()).unwrap_or("bak"),
        std::process::id()
    ));
    std::fs::copy(plain, &backup).map_err(|e| e.to_string())?;
    match write_secure(plain, &bytes) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(true)
        }
        Err(e) => {
            // Restore the original if write_secure removed it before failing.
            if !plain.exists() {
                let _ = std::fs::copy(&backup, plain);
            }
            let _ = std::fs::remove_file(&backup);
            Err(e)
        }
    }
}

// ------------------------------------------------------------ session DB ----

fn is_session_file(name: &str) -> bool {
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .unwrap_or(name);
    base == "session.db" || (base.starts_with("session-") && base.ends_with(".db"))
}

fn account_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root.join("accounts")) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            }
        }
    }
    dirs
}

/// Encrypts every session DB file in place (`x.db` -> `x.db.dpapi`).
/// Protocol per file: rename plain -> `x.db.sealing`, encrypt to
/// `x.db.dpapi`, delete sealing. A crash anywhere leaves a state that
/// `unseal_sessions` can recover without losing the newest copy.
pub fn seal_sessions(root: &Path) -> VResult<()> {
    let mut first_err = None;
    for dir in account_dirs(root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_session_file(&name) {
                continue;
            }
            if let Err(e) = seal_one(&entry.path()) {
                first_err.get_or_insert(e);
            }
        }
    }
    match first_err {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

fn sealing_path(plain: &Path) -> PathBuf {
    let mut s = plain.as_os_str().to_os_string();
    s.push(".sealing");
    PathBuf::from(s)
}

fn seal_one(plain: &Path) -> VResult<()> {
    let sealing = sealing_path(plain);
    if sealing.exists() {
        // Leftover from a crashed seal: it holds the newest plaintext.
        let _ = std::fs::remove_file(plain);
        std::fs::rename(&sealing, plain).map_err(|e| e.to_string())?;
    }
    let bytes = std::fs::read(plain).map_err(|e| e.to_string())?;
    let blob = protect(&bytes)?;
    if unprotect(&blob)? != bytes {
        return err("verifikasi enkripsi session gagal; plaintext tidak diubah");
    }
    std::fs::rename(plain, &sealing).map_err(|e| e.to_string())?;
    if let Err(e) = atomic_write(&secure_path(plain), &blob) {
        let _ = std::fs::rename(&sealing, plain);
        return Err(e);
    }
    std::fs::remove_file(&sealing).map_err(|e| e.to_string())?;
    Ok(())
}

/// Startup counterpart: recover any crashed seal, then decrypt sealed
/// session files back to plaintext for the protocol library.
pub fn unseal_sessions(root: &Path) -> VResult<()> {
    let mut first_err = None;
    for dir in account_dirs(root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        for name in &names {
            if let Some(base) = name.strip_suffix(".sealing") {
                if is_session_file(base) {
                    // Crashed mid-seal: sealing copy is the newest plaintext.
                    let plain = dir.join(base);
                    let _ = std::fs::remove_file(&plain);
                    let _ = std::fs::remove_file(secure_path(&plain));
                    if let Err(e) = std::fs::rename(dir.join(name), &plain) {
                        first_err.get_or_insert(e.to_string());
                    }
                }
            }
        }
        for name in &names {
            if let Some(base) = name.strip_suffix(".dpapi") {
                if is_session_file(base) {
                    let plain = dir.join(base);
                    if plain.exists() {
                        // Plaintext already present (crash while running, or
                        // restored backup): it is newer than the sealed copy.
                        let _ = std::fs::remove_file(dir.join(name));
                        continue;
                    }
                    match std::fs::read(dir.join(name))
                        .map_err(|e| e.to_string())
                        .and_then(|b| unprotect(&b))
                        .and_then(|bytes| atomic_write(&plain, &bytes))
                    {
                        Ok(()) => {
                            let _ = std::fs::remove_file(dir.join(name));
                        }
                        Err(e) => {
                            first_err.get_or_insert(e);
                        }
                    }
                }
            }
        }
    }
    match first_err {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

/// Migrates registry + per-account chats/settings to DPAPI form.
/// Returns a human summary; errors are reported, data is never deleted on
/// failure (see `migrate_file`).
pub fn migrate_root(root: &Path) -> VResult<usize> {
    // Probe DPAPI first: if it does not work on this machine, touch nothing.
    let probe = protect(b"whatsapp-dual-dpapi-probe")?;
    if unprotect(&probe)? != b"whatsapp-dual-dpapi-probe" {
        return err("DPAPI tidak berfungsi di mesin ini; data tidak diubah");
    }
    let mut migrated = 0;
    let mut first_err = None;
    let mut targets = vec![root.join("accounts.json")];
    for dir in account_dirs(root) {
        targets.push(dir.join("chats.json"));
        targets.push(dir.join("settings.json"));
    }
    for target in targets {
        match migrate_file(&target) {
            Ok(true) => migrated += 1,
            Ok(false) => {}
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    match first_err {
        None => Ok(migrated),
        Some(e) => Err(e),
    }
}

// ------------------------------------------------- password backup archive ----

const BACKUP_MAGIC: &[u8] = b"WADUALBK1\n";
const PBKDF2_ITERATIONS: u32 = 600_000;

#[derive(Serialize, Deserialize)]
struct BackupFile {
    path: String,
    data_b64: String,
}

#[derive(Serialize, Deserialize)]
struct BackupPayload {
    version: u32,
    created_unix: i64,
    app_version: String,
    /// Cache folders (avatars/media/previews/stickers/audio/sounds) are
    /// deliberately excluded; they re-download after restore.
    excluded_caches: bool,
    files: Vec<BackupFile>,
}

fn random_bytes<const N: usize>() -> VResult<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| format!("RNG gagal: {e}"))?;
    Ok(buf)
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        key_block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let ipad: Vec<u8> = key_block.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = key_block.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut block = salt.to_vec();
    block.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &block);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    out
}

fn backup_cipher(password: &str, salt: &[u8]) -> aes_gcm::Aes256Gcm {
    use aes_gcm::KeyInit;
    let key = pbkdf2_hmac_sha256(password.as_bytes(), salt, PBKDF2_ITERATIONS);
    aes_gcm::Aes256Gcm::new((&key).into())
}

fn collect_backup_files(root: &Path) -> VResult<Vec<BackupFile>> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut files = Vec::new();
    let mut push = |rel: &str, bytes: Vec<u8>| {
        files.push(BackupFile {
            path: rel.to_string(),
            data_b64: b64.encode(bytes),
        });
    };
    match read_secure(&root.join("accounts.json"))? {
        Some(bytes) => push("accounts.json", bytes),
        None => return err("accounts.json tidak ditemukan; belum ada akun untuk dibackup"),
    }
    // Global theme choice rides along when present (older backups lack it).
    if let Some(bytes) = read_secure(&root.join("theme.json"))? {
        push("theme.json", bytes);
    }
    // Same for the pause-background preference.
    if let Some(bytes) = read_secure(&root.join("pause-background.json"))? {
        push("pause-background.json", bytes);
    }
    for dir in account_dirs(root) {
        let Some(id) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if crate::accounts::AccountId::new(id).is_none() {
            continue;
        }
        for name in ["chats.json", "settings.json"] {
            if let Some(bytes) = read_secure(&dir.join(name))? {
                push(&format!("accounts/{id}/{name}"), bytes);
            }
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "session.txt" || is_session_file(&name) {
                    let bytes = std::fs::read(entry.path()).map_err(|e| e.to_string())?;
                    push(&format!("accounts/{id}/{name}"), bytes);
                } else if let Some(base) = name.strip_suffix(".dpapi") {
                    if is_session_file(base) && !dir.join(base).exists() {
                        // Sealed session (app was closed when exported via a
                        // future path): store its plaintext inside the
                        // password-encrypted archive.
                        let blob = std::fs::read(entry.path()).map_err(|e| e.to_string())?;
                        push(&format!("accounts/{id}/{base}"), unprotect(&blob)?);
                    }
                }
            }
        }
    }
    Ok(files)
}

/// Exports registry + per-account session/chats/settings into one
/// password-encrypted file. Caches and logs are excluded on purpose.
pub fn export_backup(root: &Path, dest: &Path, password: &str) -> VResult<usize> {
    use aes_gcm::aead::{Aead, Payload};
    if password.chars().count() < 8 {
        return err("password backup minimal 8 karakter");
    }
    let files = collect_backup_files(root)?;
    let count = files.len();
    let payload = BackupPayload {
        version: 1,
        created_unix: chrono::Utc::now().timestamp(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        excluded_caches: true,
        files,
    };
    let plain = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let salt = random_bytes::<16>()?;
    let nonce = random_bytes::<12>()?;
    let cipher = backup_cipher(password, &salt);
    let mut aad = BACKUP_MAGIC.to_vec();
    aad.extend_from_slice(&salt);
    let ciphertext = cipher
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: &plain,
                aad: &aad,
            },
        )
        .map_err(|_| "enkripsi backup gagal".to_string())?;
    let mut out = BACKUP_MAGIC.to_vec();
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    atomic_write(dest, &out)?;
    Ok(count)
}

fn valid_backup_path(path: &str) -> bool {
    if path == "accounts.json" || path == "theme.json" || path == "pause-background.json" {
        return true;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() != 3 || parts[0] != "accounts" {
        return false;
    }
    if crate::accounts::AccountId::new(parts[1]).is_none() {
        return false;
    }
    let name = parts[2];
    name == "chats.json"
        || name == "settings.json"
        || name == "session.txt"
        || is_session_file(name)
}

/// Decrypts and fully validates a backup file. Wrong password or a damaged
/// file is an error here, before anything on disk is touched.
fn read_backup(src: &Path, password: &str) -> VResult<BackupPayload> {
    use aes_gcm::aead::{Aead, Payload};
    use base64::Engine;
    let data = std::fs::read(src).map_err(|e| e.to_string())?;
    let header = BACKUP_MAGIC.len() + 16 + 12;
    if data.len() <= header || !data.starts_with(BACKUP_MAGIC) {
        return err("file ini bukan backup WhatsApp Dual yang valid");
    }
    let salt = &data[BACKUP_MAGIC.len()..BACKUP_MAGIC.len() + 16];
    let nonce: [u8; 12] = data[BACKUP_MAGIC.len() + 16..header]
        .try_into()
        .map_err(|_| "header backup rusak".to_string())?;
    let cipher = backup_cipher(password, salt);
    let mut aad = BACKUP_MAGIC.to_vec();
    aad.extend_from_slice(salt);
    let plain = cipher
        .decrypt(
            (&nonce).into(),
            Payload {
                msg: &data[header..],
                aad: &aad,
            },
        )
        .map_err(|_| {
            "password salah atau file backup rusak; tidak ada data yang diubah".to_string()
        })?;
    let payload: BackupPayload =
        serde_json::from_slice(&plain).map_err(|_| "isi backup tidak valid".to_string())?;
    if payload.version != 1 || payload.files.is_empty() {
        return err("versi backup tidak didukung");
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut seen = std::collections::HashSet::new();
    let mut has_registry = false;
    for f in &payload.files {
        if !valid_backup_path(&f.path) || !seen.insert(f.path.clone()) {
            return err(format!("path backup tidak valid: {}", f.path));
        }
        b64.decode(&f.data_b64)
            .map_err(|_| format!("isi backup rusak pada {}", f.path))?;
        has_registry |= f.path == "accounts.json";
    }
    if !has_registry {
        return err("backup tidak berisi accounts.json");
    }
    Ok(payload)
}

pub fn pending_restore_dir(root: &Path) -> PathBuf {
    root.join("restore-pending")
}

/// Validates the backup, then stages it for application at next startup
/// (accounts are connected right now; swapping session files under them
/// would corrupt state). Returns the number of staged files.
pub fn stage_restore(root: &Path, src: &Path, password: &str) -> VResult<usize> {
    use base64::Engine;
    let payload = read_backup(src, password)?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let staging = pending_restore_dir(root);
    let tmp = root.join(format!("restore-pending.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for f in &payload.files {
        let dest = tmp.join(&f.path);
        let bytes = b64.decode(&f.data_b64).map_err(|e| e.to_string())?;
        atomic_write(&dest, &bytes)?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::rename(&tmp, &staging).map_err(|e| e.to_string())?;
    Ok(payload.files.len())
}

/// Applies a staged restore at startup, before anything loads the data.
/// Current data is moved aside to `pre-restore-backup-<ts>` first (never
/// deleted), so a bad restore can be undone manually. Returns true when a
/// restore was applied.
pub fn apply_pending_restore(root: &Path) -> VResult<bool> {
    let staging = pending_restore_dir(root);
    if !staging.join("accounts.json").exists() {
        return Ok(false);
    }
    let stamp = chrono::Utc::now().timestamp();
    let backup_dir = root.join(format!("pre-restore-backup-{stamp}"));
    std::fs::create_dir_all(&backup_dir).map_err(|e| e.to_string())?;

    // Move current sensitive data aside.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut aside = vec!["accounts", "accounts.json", "accounts.json.dpapi"];
    if staging.join("theme.json").exists() {
        aside.extend(["theme.json", "theme.json.dpapi"]);
    }
    if staging.join("pause-background.json").exists() {
        aside.extend(["pause-background.json", "pause-background.json.dpapi"]);
    }
    for name in aside {
        let from = root.join(name);
        if from.exists() {
            let to = backup_dir.join(name);
            std::fs::rename(&from, &to).map_err(|e| {
                format!("gagal mengamankan data sekarang ({name}): {e}; restore dibatalkan")
            })?;
            moved.push((from, to));
        }
    }
    // Move staged data in; roll back on failure.
    let apply = |root: &Path, staging: &Path| -> VResult<()> {
        std::fs::rename(staging.join("accounts.json"), root.join("accounts.json"))
            .map_err(|e| e.to_string())?;
        if staging.join("theme.json").exists() {
            std::fs::rename(staging.join("theme.json"), root.join("theme.json"))
                .map_err(|e| e.to_string())?;
        }
        if staging.join("pause-background.json").exists() {
            std::fs::rename(
                staging.join("pause-background.json"),
                root.join("pause-background.json"),
            )
            .map_err(|e| e.to_string())?;
        }
        if staging.join("accounts").exists() {
            std::fs::rename(staging.join("accounts"), root.join("accounts"))
                .map_err(|e| e.to_string())?;
        } else {
            std::fs::create_dir_all(root.join("accounts")).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    if let Err(e) = apply(root, &staging) {
        // Best-effort rollback of the original data.
        let _ = std::fs::remove_file(root.join("accounts.json"));
        let _ = std::fs::remove_file(root.join("theme.json"));
        let _ = std::fs::remove_file(root.join("pause-background.json"));
        let _ = std::fs::remove_dir_all(root.join("accounts"));
        for (from, to) in moved.iter().rev() {
            let _ = std::fs::rename(to, from);
        }
        return Err(format!(
            "restore gagal diterapkan ({e}); data lama dikembalikan, staging disimpan di {}",
            staging.display()
        ));
    }
    let _ = std::fs::remove_dir_all(&staging);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "whatsapp-dual-vault-{name}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dummy_data(root: &Path) {
        let acct = root.join("accounts").join("default");
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::write(
            root.join("accounts.json"),
            br#"{"accounts":[{"id":"default","label":"Akun 1"}],"active":"default","next_account":2}"#,
        )
        .unwrap();
        std::fs::write(acct.join("chats.json"), br#"{"chats":{}}"#).unwrap();
        std::fs::write(acct.join("settings.json"), br#"{"theme":"dark"}"#).unwrap();
        std::fs::write(acct.join("session.txt"), b"session-1.db").unwrap();
        std::fs::write(acct.join("session-1.db"), b"sqlite-keys-dummy").unwrap();
        std::fs::create_dir_all(acct.join("media")).unwrap();
        std::fs::write(acct.join("media").join("big.bin"), vec![7u8; 1000]).unwrap();
    }

    #[test]
    fn migrate_encrypts_and_removes_plaintext() {
        let root = temp_root("migrate");
        dummy_data(&root);
        let n = migrate_root(&root).unwrap();
        assert_eq!(n, 3);
        assert!(!root.join("accounts.json").exists());
        assert!(root.join("accounts.json.dpapi").exists());
        let acct = root.join("accounts").join("default");
        assert!(!acct.join("chats.json").exists());
        assert_eq!(
            read_secure(&acct.join("chats.json")).unwrap().unwrap(),
            br#"{"chats":{}}"#
        );
        // Session DB is sealed/unsealed separately, not by migrate_root.
        assert!(acct.join("session-1.db").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn seal_unseal_session_round_trip_and_crash_recovery() {
        let root = temp_root("seal");
        dummy_data(&root);
        let acct = root.join("accounts").join("default");
        seal_sessions(&root).unwrap();
        assert!(!acct.join("session-1.db").exists());
        assert!(acct.join("session-1.db.dpapi").exists());
        unseal_sessions(&root).unwrap();
        assert_eq!(
            std::fs::read(acct.join("session-1.db")).unwrap(),
            b"sqlite-keys-dummy"
        );
        assert!(!acct.join("session-1.db.dpapi").exists());

        // Crash mid-seal: .sealing left behind must win over a stale .dpapi.
        std::fs::write(acct.join("session-1.db.sealing"), b"newer-keys").unwrap();
        std::fs::write(acct.join("session-1.db.dpapi"), b"stale").unwrap();
        unseal_sessions(&root).unwrap();
        assert_eq!(
            std::fs::read(acct.join("session-1.db")).unwrap(),
            b"newer-keys"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_round_trip_wrong_password_and_restore() {
        let root = temp_root("backup");
        dummy_data(&root);
        migrate_root(&root).unwrap();
        let dest = root.join("backup.wadual");
        let count = export_backup(&root, &dest, "password-benar").unwrap();
        assert!(count >= 5);
        let raw = std::fs::read(&dest).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"sqlite"));

        // Wrong password: rejected, nothing staged.
        assert!(stage_restore(&root, &dest, "password-salah").is_err());
        assert!(!pending_restore_dir(&root).exists());

        // Damage current data, then restore from backup.
        let acct = root.join("accounts").join("default");
        std::fs::write(acct.join("session-1.db"), b"rusak").unwrap();
        stage_restore(&root, &dest, "password-benar").unwrap();
        assert!(apply_pending_restore(&root).unwrap());
        assert_eq!(
            std::fs::read(acct.join("session-1.db")).unwrap(),
            b"sqlite-keys-dummy"
        );
        // Pre-restore backup kept the damaged state aside, not deleted.
        assert!(std::fs::read_dir(&root).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("pre-restore-backup-")
        }));
        // Restored plaintext registry/chats migrate back to DPAPI form.
        migrate_root(&root).unwrap();
        assert!(root.join("accounts.json.dpapi").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pbkdf2_known_vector() {
        // RFC 7914 test vector, first 32 bytes.
        let out = pbkdf2_hmac_sha256(b"password", b"salt", 1);
        let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
    }
}
