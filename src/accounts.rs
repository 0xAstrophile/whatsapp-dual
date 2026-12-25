//! Account registry and per-account data folders.
//!
//! The upstream v0.2.8 app kept everything directly under
//! `%APPDATA%\whatsapp-rs`. This fork keeps a small registry there and moves
//! each account's session, chats, settings and caches into
//! `accounts\<account-id>\`. The move is deliberately conservative: existing
//! files are renamed, never deleted, and a destination that already exists is
//! never overwritten.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

/// Stable identifier for one linked WhatsApp account. It is also the folder
/// name, so it is restricted to a conservative, path-safe alphabet.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(String);

impl AccountId {
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        Self::is_valid(&value).then_some(Self(value))
    }

    pub fn is_valid(value: &str) -> bool {
        // Also reject Windows device names: they cannot be ordinary folders.
        let stem = value.split('-').next().unwrap_or(value);
        let reserved = matches!(stem, "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && stem.as_bytes()[3].is_ascii_digit());
        !reserved
            && !value.is_empty()
            && value.len() <= 64
            && value
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            && !value.starts_with(['-', '_'])
            && !value.ends_with(['-', '_'])
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: AccountId,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub accounts: Vec<AccountProfile>,
    pub active: AccountId,
    /// Next generated `account-N` suffix. Monotonic, so a removed account's
    /// id (and its old toast tags / texture names) is never reused.
    #[serde(default)]
    pub next_account: u64,
}

impl Registry {
    pub fn active_index(&self) -> usize {
        self.accounts
            .iter()
            .position(|a| a.id == self.active)
            .unwrap_or(0)
    }

    pub fn profile(&self, id: &AccountId) -> Option<&AccountProfile> {
        self.accounts.iter().find(|a| &a.id == id)
    }
}

/// Root data folder. `WHATSAPP_RS_DATA_DIR` is an explicit override for tests
/// and portable installs; normal Windows installs keep upstream's location.
pub fn root_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WHATSAPP_RS_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| ".".into());
    base.join("whatsapp-rs")
}

pub fn accounts_dir(root: &Path) -> PathBuf {
    root.join("accounts")
}

pub fn account_dir(root: &Path, id: &AccountId) -> PathBuf {
    accounts_dir(root).join(id.as_str())
}

/// Account folders removed in this process. Detached download/preview tasks
/// may finish after the folder is deleted; path helpers consult this set and
/// refuse to recreate a removed account's folder.
static REMOVED_DIRS: std::sync::Mutex<Option<HashSet<PathBuf>>> = std::sync::Mutex::new(None);

pub fn mark_removed(dir: &Path) {
    if let Ok(mut set) = REMOVED_DIRS.lock() {
        set.get_or_insert_default().insert(dir.to_path_buf());
    }
}

pub fn unmark_removed(dir: &Path) {
    if let Ok(mut set) = REMOVED_DIRS.lock() {
        if let Some(set) = set.as_mut() {
            set.remove(dir);
        }
    }
}

pub fn is_removed(dir: &Path) -> bool {
    REMOVED_DIRS
        .lock()
        .map(|set| set.as_ref().is_some_and(|set| set.contains(dir)))
        .unwrap_or(false)
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn registry_path(root: &Path) -> PathBuf {
    root.join("accounts.json")
}

const LEGACY_ENTRIES: &[&str] = &[
    "session.txt",
    "chats.json",
    "settings.json",
    "avatars",
    "stickers",
    "audio",
    "media",
    "previews",
    "sounds",
    "preset-sounds",
];

fn is_legacy_session_file(name: &str) -> bool {
    name == "session.db"
        || name == "session.db-wal"
        || name == "session.db-shm"
        || (name.starts_with("session-") && name.contains(".db"))
}

/// Moves the upstream single-account layout into `accounts/default`.
/// Returns true when anything was moved.
pub fn migrate_legacy(root: &Path) -> std::io::Result<bool> {
    let default_id = AccountId::new("default").expect("valid id");
    let dest = account_dir(root, &default_id);
    std::fs::create_dir_all(&dest)?;
    let mut moved = false;

    let mut names: Vec<String> = LEGACY_ENTRIES.iter().map(|s| s.to_string()).collect();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_legacy_session_file(&name) && !names.contains(&name) {
                names.push(name);
            }
        }
    }

    if is_symlink(&dest) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "accounts/default is a symlink/junction; refusing to migrate into it",
        ));
    }
    let mut conflicts = Vec::new();
    for name in names {
        let from = root.join(&name);
        let to = dest.join(&name);
        if from.exists() && to.exists() {
            conflicts.push(name);
        } else if from.exists() {
            std::fs::rename(&from, &to)?;
            moved = true;
        }
    }
    if !conflicts.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!(
                "legacy data conflicts with accounts/default ({}); nothing was overwritten, resolve manually",
                conflicts.join(", ")
            ),
        ));
    }
    Ok(moved)
}

fn sanitized(mut registry: Registry) -> Option<Registry> {
    let mut seen = HashSet::new();
    registry
        .accounts
        .retain(|a| AccountId::is_valid(a.id.as_str()) && seen.insert(a.id.clone()));
    for (i, account) in registry.accounts.iter_mut().enumerate() {
        account.label = clean_label(&account.label).unwrap_or_else(|| format!("Akun {}", i + 1));
    }
    if registry.accounts.is_empty() {
        return None;
    }
    // Labels identify accounts in toasts/dialogs, so keep them unique.
    let mut labels = HashSet::new();
    for (i, account) in registry.accounts.iter_mut().enumerate() {
        if !labels.insert(account.label.to_lowercase()) {
            account.label = format!("{} ({})", account.label, i + 1);
            labels.insert(account.label.to_lowercase());
        }
    }
    if !registry.accounts.iter().any(|a| a.id == registry.active) {
        registry.active = registry.accounts[0].id.clone();
    }
    let max_suffix = registry
        .accounts
        .iter()
        .filter_map(|a| a.id.as_str().strip_prefix("account-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(1);
    registry.next_account = registry
        .next_account
        .max(max_suffix + 1)
        .max(registry.accounts.len() as u64 + 1)
        .max(2);
    Some(registry)
}

pub fn clean_label(label: &str) -> Option<String> {
    // Strip control and bidi-override characters: a label must not be able to
    // spoof another account in a toast or dialog. Collapse whitespace too.
    let cleaned: String = label
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
                )
        })
        .collect();
    let label = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    (!label.is_empty()).then(|| label.chars().take(80).collect())
}

fn label_taken(registry: &Registry, label: &str, except: Option<&AccountId>) -> bool {
    registry
        .accounts
        .iter()
        .any(|a| Some(&a.id) != except && a.label.eq_ignore_ascii_case(label))
}

fn has_legacy_data(root: &Path) -> bool {
    LEGACY_ENTRIES.iter().any(|name| root.join(name).exists())
        || std::fs::read_dir(root).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|e| is_legacy_session_file(&e.file_name().to_string_lossy()))
        })
}

fn recovered_profiles(root: &Path) -> Vec<AccountProfile> {
    let mut ids: Vec<AccountId> = std::fs::read_dir(accounts_dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir() && !is_symlink(&e.path()))
        .filter_map(|e| AccountId::new(e.file_name().to_string_lossy().to_string()))
        .collect();
    ids.sort_by(|a, b| {
        let rank = |id: &AccountId| {
            if id.as_str() == "default" {
                (0, 0)
            } else if let Some(n) = id
                .as_str()
                .strip_prefix("account-")
                .and_then(|n| n.parse::<u64>().ok())
            {
                (1, n)
            } else {
                (2, 0)
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    ids.into_iter()
        .enumerate()
        .map(|(i, id)| AccountProfile {
            id,
            label: format!("Akun {}", i + 1),
        })
        .collect()
}

pub fn save_registry(root: &Path, registry: &Registry) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let bytes = serde_json::to_vec_pretty(registry).map_err(std::io::Error::other)?;
    // Registry is DPAPI-sealed at rest (labels identify the accounts).
    crate::vault::write_secure(&registry_path(root), &bytes).map_err(std::io::Error::other)
}

/// Loads the registry, migrating the upstream single-account layout on first
/// run. A corrupt registry is preserved as `accounts.json.corrupt` instead of
/// being silently discarded, and existing account folders are recovered into
/// a fresh registry rather than being orphaned.
pub fn load_or_migrate(root: &Path) -> std::io::Result<Registry> {
    std::fs::create_dir_all(root)?;
    let path = registry_path(root);
    if crate::vault::secure_exists(&path) {
        // A DPAPI decrypt failure is fatal (fail closed): recovering by
        // scanning folders would silently rename accounts and could mask
        // data belonging to another Windows user.
        let raw = crate::vault::read_secure(&path).map_err(std::io::Error::other)?;
        match raw
            .and_then(|b| serde_json::from_slice::<Registry>(&b).ok())
            .and_then(sanitized)
        {
            Some(mut registry) => {
                // A crash during the first migration can leave legacy files
                // beside a valid registry. Finish the move (never overwrite)
                // and make sure the migrated default account is listed.
                if has_legacy_data(root) {
                    migrate_legacy(root)?;
                    let default_id = AccountId::new("default").expect("valid id");
                    if registry.profile(&default_id).is_none() {
                        registry.accounts.insert(
                            0,
                            AccountProfile {
                                id: default_id,
                                label: "Akun 1".into(),
                            },
                        );
                        save_registry(root, &registry)?;
                    }
                }
                for account in &registry.accounts {
                    let dir = account_dir(root, &account.id);
                    if is_symlink(&dir) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!(
                                "account folder {} is a symlink/junction; refusing to use it",
                                account.id
                            ),
                        ));
                    }
                    std::fs::create_dir_all(dir)?;
                }
                return Ok(registry);
            }
            None => {
                // Preserve the unreadable registry under a unique name. If
                // that fails, fail closed instead of overwriting evidence.
                let stamp = chrono::Utc::now().timestamp_millis();
                let mut backup = root.join(format!("accounts.json.corrupt-{stamp}"));
                let mut n = 2;
                while backup.exists()
                    || crate::vault::secure_path(&backup).exists()
                {
                    backup = root.join(format!("accounts.json.corrupt-{stamp}-{n}"));
                    n += 1;
                }
                if path.exists() {
                    std::fs::rename(&path, &backup)?;
                }
                let sealed = crate::vault::secure_path(&path);
                if sealed.exists() {
                    std::fs::rename(&sealed, crate::vault::secure_path(&backup))?;
                }
            }
        }
    }

    migrate_legacy(root)?;
    let mut accounts = recovered_profiles(root);
    if accounts.is_empty() {
        accounts.push(AccountProfile {
            id: AccountId::new("default").expect("valid id"),
            label: "Akun 1".into(),
        });
    }
    let active = accounts[0].id.clone();
    let next_account = accounts
        .iter()
        .filter_map(|a| a.id.as_str().strip_prefix("account-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(1)
        + 1;
    let registry = Registry {
        accounts,
        active,
        next_account: next_account.max(2),
    };
    for account in &registry.accounts {
        std::fs::create_dir_all(account_dir(root, &account.id))?;
    }
    save_registry(root, &registry)?;
    Ok(registry)
}

/// Adds a fresh, empty account. It does not touch any existing session.
/// The in-memory registry is only updated after the new registry is saved.
pub fn add_account(
    root: &Path,
    registry: &mut Registry,
    label: Option<String>,
) -> std::io::Result<AccountProfile> {
    let mut n = registry
        .next_account
        .max(registry.accounts.len() as u64 + 1)
        .max(2);
    let id = loop {
        let candidate = AccountId::new(format!("account-{n}")).expect("valid generated id");
        if registry.profile(&candidate).is_none() && !account_dir(root, &candidate).exists() {
            break candidate;
        }
        n += 1;
    };
    let label = label
        .as_deref()
        .and_then(clean_label)
        .unwrap_or_else(|| format!("Akun {n}"));
    if label_taken(registry, &label, None) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("label akun \"{label}\" sudah dipakai akun lain"),
        ));
    }
    let profile = AccountProfile {
        id: id.clone(),
        label,
    };
    std::fs::create_dir_all(account_dir(root, &id))?;
    let mut next = registry.clone();
    next.accounts.push(profile.clone());
    next.active = id;
    next.next_account = n + 1;
    save_registry(root, &next)?;
    *registry = next;
    Ok(profile)
}

/// Moves one account up/down in switcher order and persists the order.
pub fn move_account(
    root: &Path,
    registry: &mut Registry,
    id: &AccountId,
    up: bool,
) -> std::io::Result<bool> {
    let Some(index) = registry.accounts.iter().position(|a| &a.id == id) else {
        return Ok(false);
    };
    let other = if up {
        index.checked_sub(1)
    } else if index + 1 < registry.accounts.len() {
        Some(index + 1)
    } else {
        None
    };
    let Some(other) = other else { return Ok(false) };
    let mut next = registry.clone();
    next.accounts.swap(index, other);
    save_registry(root, &next)?;
    *registry = next;
    Ok(true)
}

/// Renames one account label. Returns false when the account or label is invalid.
pub fn rename_account(
    root: &Path,
    registry: &mut Registry,
    id: &AccountId,
    label: &str,
) -> std::io::Result<bool> {
    let Some(label) = clean_label(label) else {
        return Ok(false);
    };
    if label_taken(registry, &label, Some(id)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("label akun \"{label}\" sudah dipakai akun lain"),
        ));
    }
    let mut next = registry.clone();
    let Some(profile) = next.accounts.iter_mut().find(|a| &a.id == id) else {
        return Ok(false);
    };
    profile.label = label;
    save_registry(root, &next)?;
    *registry = next;
    Ok(true)
}

/// Removes one account from the registry and deletes only that account's
/// folder. The last remaining account is never removed by this function.
/// If saving the registry fails, the in-memory registry is left unchanged.
/// If folder deletion fails after the registry was saved, the in-memory
/// registry still matches disk and the error is returned to the caller.
pub fn remove_account(
    root: &Path,
    registry: &mut Registry,
    id: &AccountId,
) -> std::io::Result<bool> {
    if registry.accounts.len() <= 1 || registry.profile(id).is_none() {
        return Ok(false);
    }
    let dir = account_dir(root, id);
    // Defense in depth: the id alphabet already prevents traversal, but only
    // ever delete a direct child of accounts/.
    if dir.parent() != Some(accounts_dir(root).as_path()) {
        return Ok(false);
    }
    let mut next = registry.clone();
    next.accounts.retain(|a| &a.id != id);
    if next.active == *id {
        next.active = next.accounts[0].id.clone();
    }
    save_registry(root, &next)?;
    *registry = next;
    if is_symlink(&dir) {
        // Remove only the link itself, never its target.
        std::fs::remove_dir(&dir).or_else(|_| std::fs::remove_file(&dir))?;
    } else if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(true)
}

/// Appends one line to an account-local diagnostic log. The shared
/// `whatsapp.log` still exists for process-wide warnings.
pub fn append_account_log(root: &Path, id: &AccountId, message: &str) {
    let dir = account_dir(root, id);
    if is_removed(&dir) || std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Keep one rotated copy so the log cannot grow without bound.
    let log_path = dir.join("account.log");
    if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::rename(&log_path, dir.join("account.log.old"));
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("account.log"))
    {
        let _ = writeln!(
            file,
            "{} {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            message
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "whatsapp-rs-dual-{name}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn account_ids_are_path_safe() {
        assert!(AccountId::new("default").is_some());
        assert!(AccountId::new("account-2").is_some());
        assert!(AccountId::new("../evil").is_none());
        assert!(AccountId::new("Akun 1").is_none());
        assert!(AccountId::new("-bad").is_none());
    }

    #[test]
    fn legacy_data_migrates_to_default_without_deleting_session() {
        let root = temp_root("migrate");
        std::fs::write(root.join("chats.json"), b"{}").unwrap();
        std::fs::write(root.join("session.txt"), b"session-123.db").unwrap();
        std::fs::write(root.join("session-123.db"), b"keys").unwrap();
        std::fs::create_dir_all(root.join("avatars")).unwrap();
        std::fs::write(root.join("avatars").join("a.jpg"), b"jpg").unwrap();

        let registry = load_or_migrate(&root).unwrap();
        assert_eq!(registry.accounts.len(), 1);
        let dir = account_dir(&root, &registry.active);
        assert_eq!(std::fs::read(dir.join("session-123.db")).unwrap(), b"keys");
        assert!(dir.join("chats.json").exists());
        assert!(dir.join("avatars").join("a.jpg").exists());
        assert!(!root.join("chats.json").exists());

        // Second load is stable and does not recreate/move anything.
        let again = load_or_migrate(&root).unwrap();
        assert_eq!(again, registry);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn add_and_remove_only_touch_the_selected_account() {
        let root = temp_root("add-remove");
        let mut registry = load_or_migrate(&root).unwrap();
        let first_dir = account_dir(&root, &registry.accounts[0].id);
        std::fs::write(first_dir.join("chats.json"), b"first").unwrap();

        let second = add_account(&root, &mut registry, Some("Kerja".into())).unwrap();
        let second_dir = account_dir(&root, &second.id);
        std::fs::write(second_dir.join("chats.json"), b"second").unwrap();
        assert_eq!(registry.active, second.id);

        assert!(remove_account(&root, &mut registry, &second.id).unwrap());
        assert!(!second_dir.exists());
        assert_eq!(
            std::fs::read(first_dir.join("chats.json")).unwrap(),
            b"first"
        );
        assert_eq!(registry.accounts.len(), 1);
        let last_id = registry.accounts[0].id.clone();
        assert!(!remove_account(&root, &mut registry, &last_id).unwrap());
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn corrupt_registry_recovers_existing_account_folders() {
        let root = temp_root("corrupt-recover");
        for id in ["default", "account-2"] {
            let dir = account_dir(&root, &AccountId::new(id).unwrap());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("chats.json"), id).unwrap();
        }
        std::fs::write(root.join("accounts.json"), b"not json").unwrap();
        let registry = load_or_migrate(&root).unwrap();
        assert_eq!(registry.accounts.len(), 2);
        assert_eq!(registry.active.as_str(), "default");
        assert!(std::fs::read_dir(&root).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("accounts.json.corrupt-")
        }));
        assert_eq!(
            std::fs::read(account_dir(&root, &registry.accounts[1].id).join("chats.json")).unwrap(),
            b"account-2"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn existing_registry_finishes_interrupted_legacy_migration() {
        let root = temp_root("finish-migrate");
        let mut registry = load_or_migrate(&root).unwrap();
        let second = add_account(&root, &mut registry, Some("Kerja".into())).unwrap();
        std::fs::write(root.join("session-legacy.db"), b"legacy-keys").unwrap();
        let loaded = load_or_migrate(&root).unwrap();
        assert_eq!(loaded.accounts.len(), 2);
        assert_eq!(loaded.active, second.id);
        assert_eq!(
            std::fs::read(account_dir(&root, &loaded.accounts[0].id).join("session-legacy.db"))
                .unwrap(),
            b"legacy-keys"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn removed_account_ids_are_not_reused_and_labels_stay_unique() {
        let root = temp_root("no-reuse");
        let mut registry = load_or_migrate(&root).unwrap();
        let second = add_account(&root, &mut registry, Some("Kerja".into())).unwrap();
        assert!(add_account(&root, &mut registry, Some("kerja".into())).is_err());
        assert!(remove_account(&root, &mut registry, &second.id).unwrap());
        let third = add_account(&root, &mut registry, Some("Kerja".into())).unwrap();
        assert_ne!(third.id, second.id);
        assert!(rename_account(&root, &mut registry, &third.id, "Akun 1").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn labels_strip_control_and_bidi_characters() {
        assert_eq!(
            clean_label("  Kerja\n\u{202e}Pribadi  ").as_deref(),
            Some("KerjaPribadi")
        );
        assert_eq!(clean_label("\u{202e}"), None);
        assert!(AccountId::new("con").is_none());
        assert!(AccountId::new("com1").is_none());
    }

    #[test]
    fn rename_only_changes_the_selected_label() {
        let root = temp_root("rename");
        let mut registry = load_or_migrate(&root).unwrap();
        let second = add_account(&root, &mut registry, None).unwrap();
        assert!(rename_account(&root, &mut registry, &second.id, "  Kerja  ").unwrap());
        assert_eq!(registry.profile(&second.id).unwrap().label, "Kerja");
        assert_eq!(registry.accounts[0].label, "Akun 1");
        assert!(!rename_account(&root, &mut registry, &second.id, "   ").unwrap());
        let _ = std::fs::remove_dir_all(root);
    }
}
