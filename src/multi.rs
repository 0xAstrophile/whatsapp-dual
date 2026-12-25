//! One window, several linked accounts.
//!
//! Each account is a separate upstream `app::App` instance with its own
//! connection, store, settings, drafts, search/filter state and data folder.
//! `MultiApp` only owns the navigation drawer, routing of notification clicks,
//! process-wide title/tray state, and add/rename/logout/remove operations.
//! With pause-background on (the default), only the selected account is
//! connected: background accounts are cleanly disconnected (never logged
//! out), keep their session/chats, show a frozen unread badge, and sync
//! what arrived when selected again. With it off, background accounts keep
//! running `logic()` so messages and notifications arrive. Either way only
//! the selected account is drawn or may claim focus/presence.

use crate::accounts::{self, AccountId, AccountProfile, Registry};
use crate::app::App;
use crate::backend;
use crate::theme::{self, bold, font, icon};
use egui::{Align2, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::path::PathBuf;


enum Dialog {
    Add { label: String },
    Rename { id: AccountId, label: String },
    Logout { id: AccountId },
    Remove { id: AccountId },
    Error(String),
    Info(String),
    Backup {
        password: String,
        confirm: String,
        path: Option<PathBuf>,
    },
    Restore {
        password: String,
        path: Option<PathBuf>,
    },
    RestoreStaged,
    Update {
        status: String,
        manifest: Option<crate::update::Manifest>,
        url_input: String,
    },
}

enum Pending {
    Switch(AccountId),
    Add,
    Rename(AccountId),
    Logout(AccountId),
    Remove(AccountId),
    Move(AccountId, bool),
    Backup,
    Restore,
    Update,
    Settings,
    NightMode,
    TogglePauseBackground,
}

/// Pause-background preference: stored globally in
/// `pause-background.json` at the data root (DPAPI-sealed, in backups,
/// like the theme choice). Default ON: only the active account stays
/// connected. Turning it off restores the old all-accounts-live behavior.
const PAUSE_PREF_FILE: &str = "pause-background.json";

fn parse_pause_pref(bytes: &[u8]) -> bool {
    // Anything unreadable keeps the default (on); only an explicit
    // `"pause_background": false` turns it off.
    let text = String::from_utf8_lossy(bytes);
    !text.replace(' ', "").contains("\"pause_background\":false")
}

fn load_pause_pref(root: &std::path::Path) -> bool {
    match crate::vault::read_secure(&root.join(PAUSE_PREF_FILE)) {
        Ok(Some(bytes)) => parse_pause_pref(&bytes),
        _ => true,
    }
}

fn save_pause_pref(root: &std::path::Path, on: bool) {
    let bytes = format!("{{\"pause_background\":{on}}}");
    let _ = crate::vault::write_secure(&root.join(PAUSE_PREF_FILE), bytes.as_bytes());
}

/// The whole policy in one place: an account is paused exactly when the
/// preference is on and it is not the active account.
fn should_pause(pause_background: bool, index: usize, active: usize) -> bool {
    pause_background && index != active
}

pub struct MultiApp {
    root: PathBuf,
    registry: Registry,
    apps: Vec<App>,
    active: usize,
    demo: bool,
    registry_error: Option<String>,
    dialog: Option<Dialog>,
    dialog_focus_surrendered: bool,
    last_title: String,
    last_background: Option<bool>,
    /// Background update check result, filled by a worker thread.
    update_result: std::sync::Arc<std::sync::Mutex<Option<crate::update::CheckResult>>>,
    update_action: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
    last_update_check: Option<std::time::Instant>,
    update_available: Option<crate::update::Manifest>,
    /// Account-switch fade: when the switch happened (overlay decays).
    switch_fade: Option<std::time::Instant>,
    saved_theme: theme::ThemeChoice,
    drawer_open: bool,
    drawer_theme_open: bool,
    pause_background: bool,
}


/// Round avatar (real picture clipped to a disc, else initials) for the drawer.
fn draw_avatar(ui: &Ui, center: egui::Pos2, r: f32, tex: Option<&egui::TextureHandle>, initials: &str, key: &str) {
    if let Some(tex) = tex {
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.vertices.push(egui::epaint::Vertex { pos: center, uv: pos2(0.5, 0.5), color: Color32::WHITE });
        let n = 40;
        for k in 0..=n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            mesh.vertices.push(egui::epaint::Vertex {
                pos: center + vec2(a.cos() * r, a.sin() * r),
                uv: pos2(0.5 + a.cos() * 0.5, 0.5 + a.sin() * 0.5),
                color: Color32::WHITE,
            });
            if k > 0 {
                mesh.indices.extend([0, k, k + 1]);
            }
        }
        ui.painter().add(mesh);
    } else {
        ui.painter().circle_filled(center, r, theme::avatar_color(key));
        ui.painter().text(center, Align2::CENTER_CENTER, initials, bold(r * 0.68), Color32::WHITE);
    }
}

/// The app logo as a cached texture (drawer footer, dialog headers), drawn
/// from the same code as the exe/shortcut icon so every surface matches.
fn logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let key = Id::new("app-logo");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return tex;
    }
    let (rgba, w, h) = crate::icon::rgba(96);
    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    let tex = ctx.load_texture("app-logo", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

impl MultiApp {
    pub fn new(ctx: &egui::Context, demo: bool) -> MultiApp {
        let (root, registry, registry_error) = if demo {
            // Demo mode must not migrate or write the user's real data.
            let root = std::env::var_os("WHATSAPP_RS_DATA_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    std::env::temp_dir().join(format!("whatsapp-rs-demo-{}", std::process::id()))
                });
            let profile = AccountProfile {
                id: AccountId::new("default").expect("valid id"),
                label: "Demo".into(),
            };
            let work = AccountProfile {
                id: AccountId::new("account-2").expect("valid id"),
                label: "Work".into(),
            };
            (
                root,
                Registry {
                    active: profile.id.clone(),
                    accounts: vec![profile, work],
                    next_account: 3,
                },
                None,
            )
        } else {
            let root = crate::store::data_dir();
            match accounts::load_or_migrate(&root) {
                Ok(registry) => (root, registry, None),
                Err(e) => {
                    log::warn!("account registry: {e}");
                    let profile = AccountProfile {
                        id: AccountId::new("default").expect("valid id"),
                        label: "Akun 1".into(),
                    };
                    (
                        root,
                        Registry {
                            active: profile.id.clone(),
                            accounts: vec![profile],
                            next_account: 2,
                        },
                        Some(format!(
                            "Registry akun tidak bisa dimuat ({e}). App jalan dengan akun default saja; tambah/hapus akun dimatikan supaya data tidak tertimpa."
                        )),
                    )
                }
            }
        };

        // Global theme choice (default Original). Demo may override via
        // WHATSAPP_DUAL_THEME for screenshots; it never writes real data.
        if demo {
            if let Ok(k) = std::env::var("WHATSAPP_DUAL_THEME") {
                theme::set_choice_instant(theme::ThemeChoice::from_key(&k));
            } else {
                theme::load_choice(&root);
            }
        } else {
            theme::load_choice(&root);
        }
        let active = registry.active_index();
        let connect = registry_error.is_none();
        // Demo may override via WHATSAPP_DUAL_PAUSE_BG=0 for screenshots.
        let pause_background = if demo {
            std::env::var("WHATSAPP_DUAL_PAUSE_BG").map_or(true, |v| v != "0")
        } else {
            load_pause_pref(&root)
        };
        // Process-wide notification identity + toast wake: owned here, once.
        if connect && (!demo || std::env::args().any(|a| a == "--notify")) {
            crate::sys::register_notifications();
        }
        {
            let c = ctx.clone();
            let _ = crate::sys::TOAST_WAKE.set(Box::new(move || c.request_repaint()));
        }
        let apps: Vec<App> = registry
            .accounts
            .iter()
            .enumerate()
            .map(|(i, profile)| {
                let dir = accounts::account_dir(&root, &profile.id);
                if !demo && connect {
                    accounts::append_account_log(&root, &profile.id, "account instance started");
                }
                App::new_account(
                    ctx,
                    demo,
                    profile,
                    dir,
                    i == active && connect,
                    true,
                    connect,
                    // Startup connects only the active account.
                    should_pause(pause_background, i, active),
                )
            })
            .collect();

        // Warnings worth showing once: orphan folders not in the registry
        // (e.g. a remove that crashed) are reported, never silently used.
        let mut warning = None;
        if connect && !demo {
            let orphans: Vec<String> = std::fs::read_dir(accounts::accounts_dir(&root))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| AccountId::new(e.file_name().to_string_lossy().to_string()))
                .filter(|id| registry.profile(id).is_none())
                .map(|id| id.to_string())
                .collect();
            if !orphans.is_empty() {
                warning = Some(format!(
                    "Ada folder akun yang tidak terdaftar di registry: {}. Folder itu tidak dipakai/dihapus otomatis; periksa manual di folder data kalau perlu.",
                    orphans.join(", ")
                ));
            }
            let dirs: Vec<PathBuf> = registry
                .accounts
                .iter()
                .map(|profile| accounts::account_dir(&root, &profile.id))
                .collect();
            let _ = std::thread::Builder::new()
                .name("cache-cleanup".into())
                .spawn(move || crate::media::prune_caches(dirs));
        }

        let mut multi = MultiApp {
            root,
            registry,
            apps,
            active,
            demo,
            registry_error,
            dialog: warning.map(Dialog::Error),
            dialog_focus_surrendered: false,
            last_title: String::new(),
            last_background: None,
            update_result: Default::default(),
            update_action: Default::default(),
            last_update_check: None,
            update_available: None,
            switch_fade: None,
            saved_theme: theme::choice(),
            drawer_open: demo && std::env::args().any(|a| a == "--drawer"),
            drawer_theme_open: false,
            pause_background,
        };
        if connect {
            // Quiet is process-wide; seed it from the active account, then
            // let set_selected apply theme/zoom/volume for that account.
            crate::sys::set_quiet(multi.apps[multi.active].quiet_until());
            let active = multi.active;
            multi.apps[active].set_selected(ctx, true);
        }
        multi.apply_background(ctx, true);
        multi
    }

    fn active_id(&self) -> AccountId {
        self.apps[self.active].account_id().clone()
    }

    fn index_of(&self, id: &AccountId) -> Option<usize> {
        self.apps.iter().position(|a| a.account_id() == id)
    }

    fn profile(&self, id: &AccountId) -> Option<&AccountProfile> {
        self.registry.profile(id)
    }

    fn label_of(&self, id: &AccountId) -> String {
        self.index_of(id)
            .map(|i| self.apps[i].switcher_name())
            .or_else(|| self.profile(id).map(|p| p.label.clone()))
            .unwrap_or_else(|| id.to_string())
    }

    fn detail_of(&self, id: &AccountId) -> String {
        self.index_of(id)
            .map(|i| self.apps[i].account_detail())
            .unwrap_or_default()
    }

    fn apply_background(&mut self, ctx: &egui::Context, force: bool) {
        if self.registry_error.is_some() {
            // Fail closed: do not touch tray/autostart from a fallback account.
            crate::backend::KEEP_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        let background = self.apps.iter().any(|a| a.background_enabled());
        if force || self.last_background != Some(background) {
            self.apps[self.active].apply_process_background(ctx, background, !self.demo);
            self.last_background = Some(background);
        }
    }

    /// Applies the pause-background policy to every account: background
    /// accounts pause first, then the active one resumes, so at most one
    /// account is ever on its way up. Idempotent; safe after any
    /// switch/add/remove/toggle.
    fn apply_pause_policy(&mut self) {
        let active = self.active;
        for (i, app) in self.apps.iter_mut().enumerate() {
            if i != active {
                app.set_paused(should_pause(self.pause_background, i, active));
            }
        }
        if let Some(app) = self.apps.get_mut(active) {
            app.set_paused(false);
        }
    }

    fn switch_to(&mut self, ctx: &egui::Context, id: &AccountId) {
        let Some(next) = self.index_of(id) else {
            return;
        };
        if next == self.active {
            return;
        }
        let previous = self.active;
        self.apps[previous].set_selected(ctx, false);
        self.apps[previous].save_now();
        self.active = next;
        // Entering an account always shows the empty "select a chat" view,
        // never that account's last open chat (notification clicks open
        // their chat explicitly after switching).
        self.apps[next].close_open_chat();
        self.apps[next].set_selected(ctx, true);
        // Old account disconnects (not logout), new one reconnects and
        // syncs what arrived while it was paused.
        self.apply_pause_policy();
        self.registry.active = id.clone();
        if !self.demo && self.registry_error.is_none() {
            if let Err(e) = accounts::save_registry(&self.root, &self.registry) {
                self.dialog = Some(Dialog::Error(format!(
                    "Akun aktif sudah diganti di window ini, tapi registry gagal disimpan: {e}"
                )));
            }
            accounts::append_account_log(&self.root, id, "account selected");
        }
        self.apply_background(ctx, false);
        if crate::motion::enabled() {
            self.switch_fade = Some(std::time::Instant::now());
        }
        ctx.request_repaint();
    }

    fn add_account(&mut self, ctx: &egui::Context, label: String) {
        if self.registry_error.is_some() {
            return;
        }
        if self.registry.accounts.len() >= 9 {
            self.dialog = Some(Dialog::Error(
                "Maksimal 9 akun dalam satu window (Ctrl+1..Ctrl+9), supaya laptop kentang tetap ringan.".into(),
            ));
            return;
        }
        let profile = if self.demo {
            let mut n = self.registry.next_account.max(2);
            let id = loop {
                let candidate = AccountId::new(format!("account-{n}")).expect("valid generated id");
                if self.registry.profile(&candidate).is_none()
                    && !accounts::account_dir(&self.root, &candidate).exists()
                {
                    break candidate;
                }
                n += 1;
            };
            let label = accounts::clean_label(&label).unwrap_or_else(|| format!("Demo {n}"));
            if self
                .registry
                .accounts
                .iter()
                .any(|a| a.label.eq_ignore_ascii_case(&label))
            {
                self.dialog = Some(Dialog::Error(format!(
                    "Label akun \"{label}\" sudah dipakai akun lain."
                )));
                return;
            }
            let profile = AccountProfile {
                id: id.clone(),
                label,
            };
            self.registry.accounts.push(profile.clone());
            self.registry.active = id;
            self.registry.next_account = n + 1;
            profile
        } else {
            match accounts::add_account(&self.root, &mut self.registry, Some(label)) {
                Ok(profile) => profile,
                Err(e) => {
                    self.dialog = Some(Dialog::Error(format!("Gagal menambah akun: {e}")));
                    return;
                }
            }
        };

        let previous = self.active;
        self.apps[previous].set_selected(ctx, false);
        self.apps[previous].save_now();
        let dir = accounts::account_dir(&self.root, &profile.id);
        if !self.demo {
            accounts::append_account_log(
                &self.root,
                &profile.id,
                "account added; waiting for QR pairing",
            );
        }
        // The new account becomes primary/selected so its QR is shown.
        // Existing accounts pause or stay live per the pause policy.
        self.apps.push(App::new_account(
            ctx, self.demo, &profile, dir, true, false, true, false,
        ));
        self.active = self.apps.len() - 1;
        let active = self.active;
        self.apps[active].set_selected(ctx, true);
        self.apply_pause_policy();
        self.apply_background(ctx, true);
        ctx.request_repaint();
    }

    fn rename_account(&mut self, id: &AccountId, label: String) {
        if self.registry_error.is_some() {
            return;
        }
        let result = if self.demo {
            match accounts::clean_label(&label) {
                Some(label)
                    if self
                        .registry
                        .accounts
                        .iter()
                        .any(|a| &a.id != id && a.label.eq_ignore_ascii_case(&label)) =>
                {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        format!("label akun \"{label}\" sudah dipakai akun lain"),
                    ))
                }
                Some(label) => {
                    if let Some(profile) = self.registry.accounts.iter_mut().find(|a| &a.id == id) {
                        profile.label = label;
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                }
                None => Ok(false),
            }
        } else {
            accounts::rename_account(&self.root, &mut self.registry, id, &label)
        };
        match result {
            Ok(true) => {
                if let Some(i) = self.index_of(id) {
                    let label = self
                        .registry
                        .profile(id)
                        .map(|p| p.label.clone())
                        .unwrap_or_default();
                    self.apps[i].set_account_label(label);
                }
            }
            Ok(false) => {
                self.dialog = Some(Dialog::Error("Label akun tidak boleh kosong.".into()));
            }
            Err(e) => {
                self.dialog = Some(Dialog::Error(format!("Gagal mengganti label akun: {e}")));
            }
        }
    }

    fn logout_account(&mut self, ctx: &egui::Context, id: &AccountId) {
        self.switch_to(ctx, id);
        if let Some(i) = self.index_of(id) {
            if !self.demo {
                accounts::append_account_log(
                    &self.root,
                    id,
                    "logout requested for this account only",
                );
            }
            self.apps[i].logout_account();
        }
    }

    fn remove_account(&mut self, ctx: &egui::Context, id: &AccountId) {
        if self.registry_error.is_some() || self.registry.accounts.len() <= 1 {
            self.dialog = Some(Dialog::Error(
                "Akun terakhir tidak bisa dihapus dari switcher. Pakai Log out kalau mau melepas tautannya.".into(),
            ));
            return;
        }
        let Some(index) = self.index_of(id) else {
            return;
        };
        let profile = self.registry.profile(id).cloned();
        let was_active = index == self.active;
        let previous_active_id = self.active_id();
        let dir = accounts::account_dir(&self.root, id);
        // Tombstone first: detached tasks finishing later must not recreate
        // this folder. Purged toasts can never route to a future account.
        accounts::mark_removed(&dir);
        crate::sys::purge_toasts(id);
        crate::media::clear_paste_dir(id);

        // Stop this account first so its session DB/chats are not recreated
        // while the folder is being removed. Other accounts keep running.
        let mut removed = self.apps.remove(index);
        removed.set_selected(ctx, false);
        removed.shutdown_account();
        drop(removed);

        if self.demo {
            self.registry.accounts.retain(|a| &a.id != id);
            if self.registry.active == *id {
                self.registry.active = self.registry.accounts[0].id.clone();
            }
            let _ = std::fs::remove_dir_all(&dir);
        } else {
            match accounts::remove_account(&self.root, &mut self.registry, id) {
                Ok(true) => {
                    // The account folder (and its log) is gone by design.
                }
                Ok(false) => {
                    self.dialog = Some(Dialog::Error("Akun tidak jadi dihapus.".into()));
                    self.restore_removed_app(ctx, profile, index);
                    return;
                }
                Err(e) => {
                    if self.registry.profile(id).is_some() {
                        // Registry save failed before deletion; folder/session
                        // are intact, so bring the instance back.
                        self.dialog = Some(Dialog::Error(format!(
                            "Gagal menghapus akun, akun dikembalikan: {e}"
                        )));
                        self.restore_removed_app(ctx, profile, index);
                        return;
                    }
                    self.dialog = Some(Dialog::Error(format!(
                        "Akun sudah dikeluarkan dari registry, tapi folder datanya gagal dihapus dan mungkin masih ada di disk: {e}"
                    )));
                }
            }
        }

        self.active = self.index_of(&self.registry.active).unwrap_or(0);
        if was_active || self.active_id() != previous_active_id {
            let active = self.active;
            self.apps[active].set_selected(ctx, true);
            ctx.request_repaint();
        }
        // If a background account was removed, the active account's
        // focus/presence state is deliberately left alone. The new active
        // account (if the removed one was active) resumes from pause.
        self.apply_pause_policy();
        self.apply_background(ctx, true);
    }

    fn restore_removed_app(
        &mut self,
        ctx: &egui::Context,
        profile: Option<AccountProfile>,
        index: usize,
    ) {
        let Some(profile) = profile else { return };
        let primary = self.registry.active == profile.id;
        let dir = accounts::account_dir(&self.root, &profile.id);
        accounts::unmark_removed(&dir);
        let paused = self.pause_background && !primary;
        let app = App::new_account(ctx, self.demo, &profile, dir, primary, false, true, paused);
        let at = index.min(self.apps.len());
        self.apps.insert(at, app);
        self.active = self.index_of(&self.registry.active).unwrap_or(0);
        if primary {
            self.apps[at].set_selected(ctx, true);
        }
        self.apply_pause_policy();
        self.apply_background(ctx, true);
    }

    fn move_account(&mut self, ctx: &egui::Context, id: &AccountId, up: bool) {
        let result = if self.demo {
            let Some(index) = self.registry.accounts.iter().position(|a| &a.id == id) else {
                return;
            };
            let other = if up {
                index.checked_sub(1)
            } else {
                (index + 1 < self.registry.accounts.len()).then_some(index + 1)
            };
            match other {
                Some(other) => {
                    self.registry.accounts.swap(index, other);
                    Ok(true)
                }
                None => Ok(false),
            }
        } else {
            accounts::move_account(&self.root, &mut self.registry, id, up)
        };
        match result {
            Ok(true) => {
                // Reorder app instances to match the registry; the active
                // account object (and its focus/presence) does not change.
                let active_id = self.active_id();
                self.apps.sort_by_key(|app| {
                    self.registry
                        .accounts
                        .iter()
                        .position(|profile| &profile.id == app.account_id())
                        .unwrap_or(usize::MAX)
                });
                self.active = self.index_of(&active_id).unwrap_or(0);
                ctx.request_repaint();
            }
            Ok(false) => {}
            Err(e) => {
                self.dialog = Some(Dialog::Error(format!("Gagal memindah urutan akun: {e}")));
            }
        }
    }

    fn handle_pending(&mut self, ctx: &egui::Context, pending: Pending) {
        match pending {
            Pending::Switch(id) => self.switch_to(ctx, &id),
            Pending::Add => {
                if self.registry_error.is_none() {
                    self.dialog = Some(Dialog::Add {
                        label: format!("Akun {}", self.registry.accounts.len() + 1),
                    });
                }
            }
            Pending::Rename(id) => {
                let label = self
                    .profile(&id)
                    .map(|p| p.label.clone())
                    .unwrap_or_default();
                self.dialog = Some(Dialog::Rename { id, label });
            }
            Pending::Logout(id) => self.dialog = Some(Dialog::Logout { id }),
            Pending::Remove(id) => self.dialog = Some(Dialog::Remove { id }),
            Pending::Move(id, up) => self.move_account(ctx, &id, up),
            Pending::Backup => {
                self.dialog = Some(Dialog::Backup {
                    password: String::new(),
                    confirm: String::new(),
                    path: None,
                });
            }
            Pending::Restore => {
                self.dialog = Some(Dialog::Restore {
                    password: String::new(),
                    path: None,
                });
            }
            Pending::Update => {
                let (status, manifest) = match &self.update_available {
                    Some(m) => (
                        format!("Versi baru {} tersedia (sekarang {}).", m.version, crate::update::CURRENT_VERSION),
                        Some(m.clone()),
                    ),
                    None => ("Klik \u{201c}Cek update\u{201d} untuk memeriksa versi terbaru.".into(), None),
                };
                self.dialog = Some(Dialog::Update {
                    status,
                    manifest,
                    url_input: crate::update::manifest_url(&self.root).unwrap_or_default(),
                });
            }
            Pending::Settings => {
                let active = self.active;
                self.apps[active].request_settings_menu();
            }
            Pending::NightMode => {
                let dark = theme::pal(ctx.global_style().visuals.dark_mode).dark;
                let active = self.active;
                self.apps[active].toggle_night_mode(ctx, dark);
            }
            Pending::TogglePauseBackground => {
                self.pause_background = !self.pause_background;
                if !self.demo {
                    save_pause_pref(&self.root, self.pause_background);
                }
                // Off: every account reconnects and notifies again.
                // On: background accounts pause right away.
                self.apply_pause_policy();
                ctx.request_repaint();
            }
        }
    }

    fn spawn_update_check(&mut self, ctx: &egui::Context) {
        self.last_update_check = Some(std::time::Instant::now());
        let root = self.root.clone();
        let slot = self.update_result.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::update::check(&root);
            *slot.lock().unwrap() = Some(result);
            ctx.request_repaint();
        });
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        if self.demo {
            return;
        }
        // Check shortly after startup, then every 6 hours. Checking only
        // notifies; installing always needs the user's click.
        let due = match self.last_update_check {
            None => true,
            Some(t) => t.elapsed() > std::time::Duration::from_secs(6 * 3600),
        };
        if due {
            self.spawn_update_check(ctx);
        }
        if let Some(result) = self.update_result.lock().unwrap().take() {
            match result {
                crate::update::CheckResult::Available(m) => {
                    let is_new = self
                        .update_available
                        .as_ref()
                        .is_none_or(|old| old.version != m.version);
                    self.update_available = Some(m.clone());
                    if let Some(Dialog::Update { status, manifest, .. }) = &mut self.dialog {
                        *status = format!(
                            "Versi baru {} tersedia (sekarang {}). Data akun/chat tidak akan hilang.",
                            m.version,
                            crate::update::CURRENT_VERSION
                        );
                        *manifest = Some(m.clone());
                    } else if is_new && self.dialog.is_none() {
                        self.dialog = Some(Dialog::Update {
                            status: format!(
                                "Versi baru {} tersedia (sekarang {}). Data akun/chat tidak akan hilang.",
                                m.version,
                                crate::update::CURRENT_VERSION
                            ),
                            manifest: Some(m),
                            url_input: crate::update::manifest_url(&self.root)
                                .unwrap_or_default(),
                        });
                    }
                }
                crate::update::CheckResult::UpToDate => {
                    self.update_available = None;
                    if let Some(Dialog::Update { status, manifest, .. }) = &mut self.dialog {
                        *status = format!(
                            "Sudah versi terbaru ({}).",
                            crate::update::CURRENT_VERSION
                        );
                        *manifest = None;
                    }
                }
                crate::update::CheckResult::NotConfigured => {
                    if let Some(Dialog::Update { status, .. }) = &mut self.dialog {
                        *status = "Update belum dikonfigurasi: isi URL manifest GitHub Releases di bawah, lalu Simpan & cek.".into();
                    }
                }
                crate::update::CheckResult::Error(e) => {
                    if let Some(Dialog::Update { status, .. }) = &mut self.dialog {
                        *status = e;
                    } else {
                        log::warn!("cek update: {e}");
                    }
                }
            }
        }
        if let Some(result) = self.update_action.lock().unwrap().take() {
            match result {
                Ok(msg) => {
                    self.dialog = Some(Dialog::Info(msg));
                }
                Err(e) => {
                    self.dialog = Some(Dialog::Error(e));
                }
            }
        }
    }

    /// Telegram-style navigation drawer: hamburger beside the search box,
    /// sliding in over the chat list with a soft dim behind it. Everything
    /// the old account rail held lives here: accounts (switch, rename,
    /// reorder, logout, remove), add account, backup/restore/update,
    /// theme, settings and night mode.
    fn drawer_ui(&mut self, ui: &mut Ui, full: Rect) -> Option<Pending> {
        let ctx = ui.ctx().clone();
        let pal = theme::pal(ctx.global_style().visuals.dark_mode);
        let mut pending = None;

        // hamburger, beside the search box (chat list header is 64 tall,
        // search row starts under it); a dot when another account has unread
        let other_unread: usize = self
            .apps
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active)
            .map(|(_, a)| a.unread_chats())
            .sum();
        if self.dialog.is_none() {
            let hb = Rect::from_min_size(pos2(full.left() + 12.0, full.top() + 66.0), vec2(42.0, 42.0));
            let resp = ui
                .interact(hb, Id::new("drawer-hamburger"), Sense::click())
                .on_hover_text("Accounts, backup, theme and settings");
            if resp.hovered() {
                ui.painter().circle_filled(hb.center(), 20.0, pal.hover);
            }
            // three drawn lines: no icon-font dependency for the main nav button
            for dy in [-6.0, 0.0, 6.0] {
                ui.painter().hline(
                    hb.center().x - 9.0..=hb.center().x + 9.0,
                    hb.center().y + dy,
                    Stroke::new(2.0, pal.text),
                );
            }
            if other_unread > 0 {
                let c = pos2(hb.right() - 6.0, hb.top() + 8.0);
                ui.painter().circle_filled(c, 8.0, pal.badge);
                ui.painter().text(
                    c,
                    Align2::CENTER_CENTER,
                    if other_unread > 99 { "99+".into() } else { other_unread.to_string() },
                    bold(8.5),
                    pal.on_badge,
                );
            }
            if resp.clicked() {
                self.drawer_open = true;
            }
        }

        let t = crate::motion::ease_out(ctx.animate_bool_with_time(
            Id::new("drawer-anim"),
            self.drawer_open,
            if crate::motion::enabled() { 0.2 } else { 0.0 },
        ));
        if t <= 0.0 {
            return pending;
        }
        if self.drawer_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.drawer_open = false;
        }

        // Precollect account rows (with avatar textures) before the Area.
        struct Entry {
            id: AccountId,
            label: String,
            detail: String,
            initials: String,
            unread: usize,
            connected: bool,
            ready: bool,
            paused: bool,
            avatar: Option<egui::TextureHandle>,
        }
        let entries: Vec<Entry> = self
            .apps
            .iter_mut()
            .map(|app| Entry {
                id: app.account_id().clone(),
                label: app.switcher_name(),
                detail: app.account_detail(),
                initials: app.switcher_initials(),
                unread: app.unread_chats(),
                connected: app.is_connected(),
                ready: app.is_ready(),
                paused: app.is_paused(),
                avatar: app.own_avatar(),
            })
            .collect();
        let pause_background = self.pause_background;
        let active = self.active;
        let account_count = self.registry.accounts.len();
        let can_edit = self.registry_error.is_none();
        let update_hot = self.update_available.is_some();
        let theme_expanded = self.drawer_theme_open;
        let mut toggle_theme = false;
        let mut close = false;

        egui::Area::new(Id::new("drawer"))
            .fixed_pos(full.min)
            .order(egui::Order::Foreground)
            .show(&ctx, |ui| {
                let dim = ui.interact(full, Id::new("drawer-dim"), Sense::click());
                ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha((110.0 * t) as u8));
                let w = 300.0f32.min(full.width() - 40.0);
                let panel = Rect::from_min_size(
                    pos2(full.left() - w * (1.0 - t), full.top()),
                    vec2(w, full.height()),
                );
                if dim.clicked() {
                    if let Some(p) = dim.interact_pointer_pos() {
                        if !panel.contains(p) {
                            close = true;
                        }
                    }
                }
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(panel).id_salt("drawer-panel"),
                );
                child.set_clip_rect(panel);
                let ui = &mut child;
                ui.painter().rect_filled(panel, 0.0, pal.rail);
                ui.painter().vline(panel.right() - 0.5, panel.y_range(), Stroke::new(1.0, pal.line));
                // swallow clicks on the panel itself
                let _ = ui.interact(panel, Id::new("drawer-block"), Sense::click());

                let x = panel.left() + 20.0;
                let mut y = panel.top() + 24.0;
                // active profile
                if let Some(e) = entries.get(active) {
                    draw_avatar(ui, pos2(x + 30.0, y + 30.0), 30.0, e.avatar.as_ref(), &e.initials, e.id.as_str());
                    y += 74.0;
                    ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, &e.label, bold(18.0), pal.text);
                    y += 24.0;
                    if !e.detail.is_empty() {
                        ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, &e.detail, font(13.0), pal.dim);
                        y += 22.0;
                    }
                    let (dot, word) = if e.connected {
                        (theme::hex(0x25d366), "Connected")
                    } else if e.ready {
                        (theme::hex(0xf0b232), "Connecting…")
                    } else {
                        (pal.dim, "Not linked yet")
                    };
                    ui.painter().circle_filled(pos2(x + 5.0, y), 4.5, dot);
                    ui.painter().text(pos2(x + 16.0, y), Align2::LEFT_CENTER, word, font(13.0), dot);
                    y += 26.0;
                }
                ui.painter().hline(panel.left() + 20.0..=panel.right() - 20.0, y, Stroke::new(1.0, pal.line));
                y += 10.0;

                // accounts
                for (i, e) in entries.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(panel.left() + 10.0, y), vec2(w - 20.0, 52.0));
                    let resp = ui.interact(row, Id::new(("drawer-account", e.id.as_str())), Sense::click());
                    let selected = i == active;
                    if selected {
                        ui.painter().rect_filled(row, CornerRadius::same(12), pal.selected);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(row, CornerRadius::same(12), pal.hover);
                    }
                    draw_avatar(ui, pos2(row.left() + 30.0, row.center().y), 19.0, e.avatar.as_ref(), &e.initials, e.id.as_str());
                    if e.paused {
                        // dim the avatar; the row stays clickable to resume
                        ui.painter().circle_filled(
                            pos2(row.left() + 30.0, row.center().y),
                            19.0,
                            pal.rail.gamma_multiply(0.55),
                        );
                    }
                    let status = if e.paused {
                        pal.dim
                    } else if e.connected {
                        theme::hex(0x25d366)
                    } else if e.ready {
                        theme::hex(0xf0b232)
                    } else {
                        pal.dim
                    };
                    ui.painter().circle_filled(pos2(row.left() + 44.0, row.center().y + 14.0), 5.5, pal.rail);
                    ui.painter().circle_filled(pos2(row.left() + 44.0, row.center().y + 14.0), 4.0, status);
                    ui.painter().text(
                        pos2(row.left() + 60.0, row.center().y),
                        Align2::LEFT_CENTER,
                        &e.label,
                        if selected { bold(15.0) } else { font(15.0) },
                        if e.paused { pal.dim } else { pal.text },
                    );
                    if e.paused {
                        ui.painter().text(
                            pos2(row.right() - if e.unread > 0 { 52.0 } else { 14.0 }, row.center().y),
                            Align2::RIGHT_CENTER,
                            "Paused",
                            font(12.5),
                            pal.dim,
                        );
                    }
                    if e.unread > 0 {
                        let text = if e.unread > 99 { "99+".into() } else { e.unread.to_string() };
                        let g = ui.painter().layout_no_wrap(text, bold(11.0), pal.on_badge);
                        let bw = (g.size().x + 12.0).max(22.0);
                        let br = Rect::from_center_size(pos2(row.right() - 14.0 - bw / 2.0, row.center().y), vec2(bw, 20.0));
                        ui.painter().rect_filled(br, 10.0, pal.badge);
                        ui.painter().galley(br.center() - g.size() / 2.0, g, pal.on_badge);
                    }
                    if resp.clicked() {
                        pending = Some(Pending::Switch(e.id.clone()));
                        close = true;
                    }
                    let id = e.id.clone();
                    let label = e.label.clone();
                    let detail = e.detail.clone();
                    let can_remove = account_count > 1 && can_edit;
                    resp.context_menu(|ui| {
                        ui.set_min_width(220.0);
                        ui.label(egui::RichText::new(&label).font(bold(14.0)));
                        ui.label(egui::RichText::new(&detail).font(font(12.0)).color(pal.dim));
                        ui.separator();
                        if ui.button("Pindah ke akun ini").clicked() {
                            pending = Some(Pending::Switch(id.clone()));
                            close = true;
                            ui.close();
                        }
                        if ui.add_enabled(can_edit, egui::Button::new("Ganti label akun…")).clicked() {
                            pending = Some(Pending::Rename(id.clone()));
                            close = true;
                            ui.close();
                        }
                        if ui.add_enabled(can_edit && i > 0, egui::Button::new("Pindah ke atas")).clicked() {
                            pending = Some(Pending::Move(id.clone(), true));
                            ui.close();
                        }
                        if ui.add_enabled(can_edit && i + 1 < account_count, egui::Button::new("Pindah ke bawah")).clicked() {
                            pending = Some(Pending::Move(id.clone(), false));
                            ui.close();
                        }
                        if ui.button(format!("Log out ({label})…")).clicked() {
                            pending = Some(Pending::Logout(id.clone()));
                            close = true;
                            ui.close();
                        }
                        if ui.add_enabled(can_remove, egui::Button::new(format!("Hapus akun ({label})…"))).clicked() {
                            pending = Some(Pending::Remove(id.clone()));
                            close = true;
                            ui.close();
                        }
                    });
                    y += 54.0;
                }

                // menu rows
                let row_item = |ui: &mut Ui, y: f32, icon_glyph: &str, label: &str, right: Option<&str>, hot: bool| -> bool {
                    let row = Rect::from_min_size(pos2(panel.left() + 10.0, y), vec2(w - 20.0, 44.0));
                    let resp = ui.interact(row, Id::new(("drawer-row", label)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, CornerRadius::same(10), pal.hover);
                    }
                    ui.painter().text(pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, icon_glyph, font(16.0), pal.dim);
                    ui.painter().text(
                        pos2(row.left() + 50.0, row.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        if hot { bold(15.0) } else { font(15.0) },
                        if hot { pal.accent } else { pal.text },
                    );
                    if let Some(r) = right {
                        ui.painter().text(pos2(row.right() - 14.0, row.center().y), Align2::RIGHT_CENTER, r, font(13.0), pal.dim);
                    }
                    resp.clicked()
                };

                if row_item(ui, y, icon::ADD, "Add Account", None, false) && can_edit {
                    pending = Some(Pending::Add);
                    close = true;
                }
                y += 52.0;
                ui.painter().hline(panel.left() + 20.0..=panel.right() - 20.0, y, Stroke::new(1.0, pal.line));
                y += 10.0;
                if row_item(ui, y, "\u{E74E}", "Backup", None, false) {
                    pending = Some(Pending::Backup);
                    close = true;
                }
                y += 46.0;
                if row_item(ui, y, "\u{E777}", "Restore", None, false) {
                    pending = Some(Pending::Restore);
                    close = true;
                }
                y += 46.0;
                if row_item(ui, y, "\u{E72C}", if update_hot { "Update!" } else { "Update" }, None, update_hot) {
                    pending = Some(Pending::Update);
                    close = true;
                }
                y += 46.0;
                let theme_right = format!("{} ›", theme::choice().label());
                if row_item(ui, y, "\u{E790}", "Theme", Some(&theme_right), false) {
                    toggle_theme = true;
                }
                y += 46.0;
                if theme_expanded {
                    for c in theme::ThemeChoice::ALL {
                        let row = Rect::from_min_size(pos2(panel.left() + 10.0, y), vec2(w - 20.0, 36.0));
                        let resp = ui.interact(row, Id::new(("drawer-theme", c.key())), Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(row, CornerRadius::same(10), pal.hover);
                        }
                        let on = theme::choice() == c;
                        ui.painter().circle_stroke(pos2(row.left() + 58.0, row.center().y), 8.0, Stroke::new(1.5, if on { pal.accent } else { pal.dim }));
                        if on {
                            ui.painter().circle_filled(pos2(row.left() + 58.0, row.center().y), 4.0, pal.accent);
                        }
                        ui.painter().text(pos2(row.left() + 78.0, row.center().y), Align2::LEFT_CENTER, c.label(), font(14.0), pal.text);
                        if resp.clicked() && theme::set_choice(c) {
                            theme::setup_style(&ctx);
                            ctx.request_repaint();
                        }
                        y += 38.0;
                    }
                    y += 4.0;
                }
                if row_item(ui, y, "\u{E713}", "Settings", None, false) {
                    pending = Some(Pending::Settings);
                    close = true;
                }
                y += 46.0;
                if theme::choice() == theme::ThemeChoice::Original {
                    let row = Rect::from_min_size(pos2(panel.left() + 10.0, y), vec2(w - 20.0, 44.0));
                    let resp = ui.interact(row, Id::new("drawer-night"), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, CornerRadius::same(10), pal.hover);
                    }
                    ui.painter().text(pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, "\u{E708}", font(16.0), pal.dim);
                    ui.painter().text(pos2(row.left() + 50.0, row.center().y), Align2::LEFT_CENTER, "Night Mode", font(15.0), pal.text);
                    // toggle switch
                    let on = pal.dark;
                    let sw = Rect::from_center_size(pos2(row.right() - 34.0, row.center().y), vec2(40.0, 22.0));
                    ui.painter().rect_filled(sw, 11.0, if on { pal.accent } else { pal.field });
                    ui.painter().circle_filled(
                        pos2(if on { sw.right() - 11.0 } else { sw.left() + 11.0 }, sw.center().y),
                        8.0,
                        Color32::WHITE,
                    );
                    if resp.clicked() {
                        pending = Some(Pending::NightMode);
                    }
                    y += 46.0;
                }
                // Pause background accounts toggle (always visible)
                {
                    let row = Rect::from_min_size(pos2(panel.left() + 10.0, y), vec2(w - 20.0, 44.0));
                    let resp = ui
                        .interact(row, Id::new("drawer-pause-bg"), Sense::click())
                        .on_hover_text(
                            "Only the active account stays connected. Paused accounts keep their session and chats, show their last unread badge, and sync when opened. No notifications from paused accounts.",
                        );
                    if resp.hovered() {
                        ui.painter().rect_filled(row, CornerRadius::same(10), pal.hover);
                    }
                    ui.painter().text(pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, "\u{E769}", font(16.0), pal.dim);
                    ui.painter().text(pos2(row.left() + 50.0, row.center().y), Align2::LEFT_CENTER, "Pause background accounts", font(13.0), pal.text);
                    let on = pause_background;
                    let sw = Rect::from_center_size(pos2(row.right() - 30.0, row.center().y), vec2(36.0, 22.0));
                    ui.painter().rect_filled(sw, 11.0, if on { pal.accent } else { pal.field });
                    ui.painter().circle_filled(
                        pos2(if on { sw.right() - 11.0 } else { sw.left() + 11.0 }, sw.center().y),
                        8.0,
                        Color32::WHITE,
                    );
                    if resp.clicked() {
                        pending = Some(Pending::TogglePauseBackground);
                    }
                }

                // logo + version at the bottom
                let logo = logo_texture(&ctx);
                let logo_rect = Rect::from_min_size(
                    pos2(x, panel.bottom() - 58.0),
                    vec2(40.0, 40.0),
                );
                ui.painter().image(
                    logo.id(),
                    logo_rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                ui.painter().text(
                    pos2(x + 50.0, panel.bottom() - 44.0),
                    Align2::LEFT_CENTER,
                    "WhatsApp Dual",
                    bold(13.0),
                    pal.dim,
                );
                ui.painter().text(
                    pos2(x + 50.0, panel.bottom() - 24.0),
                    Align2::LEFT_CENTER,
                    format!("Version {}", env!("CARGO_PKG_VERSION")),
                    font(12.0),
                    pal.dim,
                );
            });
        if toggle_theme {
            self.drawer_theme_open = !self.drawer_theme_open;
        }
        if close {
            self.drawer_open = false;
        }
        pending
    }

    fn dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let pal = theme::pal(ctx.global_style().visuals.dark_mode);
        let screen = ctx.content_rect();
        let pause_background = self.pause_background;
        let mut keep = None;
        let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));

        egui::Area::new(Id::new("account-dialog-bg"))
            .fixed_pos(pos2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                if ui
                    .interact(screen, Id::new("account-dialog-block"), Sense::click())
                    .clicked()
                {
                    close = true;
                }
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(150));
            });

        // Actions are collected inside the egui closure and applied after it,
        // so the dialog never mutates the account list while drawing.
        enum Act {
            Add(String),
            Rename(AccountId, String),
            Logout(AccountId),
            Remove(AccountId),
            ExportBackup(PathBuf, String),
            ImportBackup(PathBuf, String),
            CheckUpdate,
            SaveUpdateUrl(String),
            DoUpdate(crate::update::Manifest),
            QuitNow,
        }
        let mut act = None;

        egui::Area::new(Id::new("account-dialog-card"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let card = pal.window;
                egui::Frame::popup(ui.style())
                    .fill(card)
                    .inner_margin(20.0)
                    .corner_radius(16.0)
                    .stroke(Stroke::new(1.0, pal.line))
                    .show(ui, |ui| {
                        ui.set_width(420.0_f32.min(screen.width() - 80.0));
                        // dialog surfaces follow the drawer/theme language (visual 8)
                        ui.style_mut().spacing.button_padding = vec2(16.0, 8.0);
                        ui.style_mut().spacing.interact_size.y = 36.0;
                        let v = &mut ui.style_mut().visuals;
                        v.widgets.inactive.corner_radius = CornerRadius::same(255);
                        v.widgets.hovered.corner_radius = CornerRadius::same(255);
                        v.widgets.active.corner_radius = CornerRadius::same(255);
                        ui.style_mut().visuals.extreme_bg_color = pal.field;
                        ui.horizontal(|ui| {
                            let logo = logo_texture(ctx);
                            ui.add(
                                egui::Image::new((logo.id(), vec2(26.0, 26.0)))
                                    .texture_options(egui::TextureOptions::LINEAR),
                            );
                            ui.label(
                                egui::RichText::new("WhatsApp Dual")
                                    .font(bold(13.0))
                                    .color(pal.dim),
                            );
                        });
                        ui.add_space(10.0);
                        match dialog {
                            Dialog::Add { mut label } => {
                                ui.label(egui::RichText::new("Tambah akun WhatsApp").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(
                                        if pause_background {
                                            "Akun lain akan pause selama akun baru ini dibuka (tidak logout, sesi tetap). Scan QR dari WhatsApp di HP untuk nomor berikutnya."
                                        } else {
                                            "Akun yang sudah login tetap jalan. Setelah ini, scan QR dari WhatsApp di HP untuk nomor berikutnya."
                                        },
                                    )
                                    .font(font(13.5))
                                    .color(pal.dim),
                                );
                                ui.add_space(12.0);
                                ui.label(egui::RichText::new("Label akun").font(font(12.5)).color(pal.dim));
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut label)
                                        .hint_text("Mis. Pribadi / Kerja")
                                        .desired_width(f32::INFINITY),
                                );
                                let enter = response.lost_focus()
                                    && ui.input(|i| i.key_pressed(Key::Enter));
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    let valid = accounts::clean_label(&label).is_some();
                                    if ui
                                        .add_enabled(valid, egui::Button::new("Tambah & tampilkan QR"))
                                        .clicked()
                                        || (enter && valid)
                                    {
                                        act = Some(Act::Add(label.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Add { label });
                                }
                            }
                            Dialog::Rename { id, mut label } => {
                                ui.label(egui::RichText::new("Ganti label akun").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(self.detail_of(&id))
                                        .font(font(13.0))
                                        .color(pal.dim),
                                );
                                ui.add_space(12.0);
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut label)
                                        .hint_text("Mis. Pribadi / Kerja")
                                        .desired_width(f32::INFINITY),
                                );
                                let enter = response.lost_focus()
                                    && ui.input(|i| i.key_pressed(Key::Enter));
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    let valid = accounts::clean_label(&label).is_some();
                                    if ui.add_enabled(valid, egui::Button::new("Simpan label")).clicked()
                                        || (enter && valid)
                                    {
                                        act = Some(Act::Rename(id.clone(), label.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Rename { id, label });
                                }
                            }
                            Dialog::Logout { id } => {
                                let label = self.label_of(&id);
                                let detail = self.detail_of(&id);
                                ui.label(
                                    egui::RichText::new(format!("Log out {label}?"))
                                        .font(bold(17.0))
                                        .color(pal.text),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{detail}\n\nHanya akun ini yang dilepas dari PC ini. Akun lain tetap login."
                                    ))
                                    .font(font(13.5))
                                    .color(pal.dim),
                                );
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    if ui.button(format!("Log out {label}")).clicked() {
                                        act = Some(Act::Logout(id.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Logout { id });
                                }
                            }
                            Dialog::Remove { id } => {
                                let label = self.label_of(&id);
                                let detail = self.detail_of(&id);
                                ui.label(
                                    egui::RichText::new(format!("Hapus akun {label} dari app?"))
                                        .font(bold(17.0))
                                        .color(pal.text),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{detail}\n\nFolder lokal akun ini (session, chats, cache, setting) akan dihapus. Akun lain tidak disentuh. Ini tidak otomatis menghapus linked device di HP; kalau mau putus total, log out dulu atau hapus linked device dari HP."
                                    ))
                                    .font(font(13.5))
                                    .color(pal.dim),
                                );
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(format!("Hapus {label}"))
                                                .fill(pal.danger),
                                        )
                                        .clicked()
                                    {
                                        act = Some(Act::Remove(id.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Remove { id });
                                }
                            }
                            Dialog::Info(message) => {
                                ui.label(egui::RichText::new("Info").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(&message).font(font(13.5)).color(pal.dim));
                                ui.add_space(14.0);
                                if ui.button("OK").clicked() {
                                    close = true;
                                }
                                if !close {
                                    keep = Some(Dialog::Info(message));
                                }
                            }
                            Dialog::Backup { mut password, mut confirm, mut path } => {
                                ui.label(egui::RichText::new("Export backup").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(
                                    "Semua akun (session + chats + settings) dibungkus satu file terenkripsi password (PBKDF2 + AES-256-GCM). Cache media/avatar tidak ikut, nanti download lagi sendiri. Simpan passwordnya baik-baik: tanpa password, backup tidak bisa dibuka, termasuk oleh Muse.",
                                ).font(font(13.5)).color(pal.dim));
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Pilih lokasi file\u{2026}").clicked() {
                                        let name = format!(
                                            "whatsapp-dual-backup-{}.wadual",
                                            chrono::Local::now().format("%Y%m%d-%H%M")
                                        );
                                        if let Some(picked) = crate::sys::pick_backup_save(
                                            crate::sys::own_window(),
                                            &name,
                                        ) {
                                            path = Some(picked);
                                        }
                                    }
                                    ui.label(egui::RichText::new(
                                        path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "belum dipilih".into()),
                                    ).font(font(12.0)).color(pal.dim));
                                });
                                ui.add_space(10.0);
                                ui.label(egui::RichText::new("Password backup (min. 8 karakter)").font(font(12.5)).color(pal.dim));
                                ui.add(egui::TextEdit::singleline(&mut password).password(true).desired_width(f32::INFINITY));
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new("Ulangi password").font(font(12.5)).color(pal.dim));
                                ui.add(egui::TextEdit::singleline(&mut confirm).password(true).desired_width(f32::INFINITY));
                                let valid = path.is_some()
                                    && password.chars().count() >= 8
                                    && password == confirm;
                                if password.chars().count() >= 8 && password != confirm {
                                    ui.label(egui::RichText::new("Password belum sama.").font(font(12.5)).color(pal.danger));
                                }
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    if ui.add_enabled(valid, egui::Button::new(egui::RichText::new("Export backup").color(pal.on_accent)).fill(pal.accent)).clicked() {
                                        act = Some(Act::ExportBackup(path.clone().unwrap(), password.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Backup { password, confirm, path });
                                }
                            }
                            Dialog::Restore { mut password, mut path } => {
                                ui.label(egui::RichText::new("Restore backup").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(
                                    "Restore mengganti semua akun/chat di app ini dengan isi backup, diterapkan saat app ditutup dan dibuka lagi. Data yang sekarang tidak dihapus: dipindah ke folder pre-restore-backup di folder data. Password salah / file rusak = tidak ada yang diubah.",
                                ).font(font(13.5)).color(pal.dim));
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Pilih file backup\u{2026}").clicked() {
                                        if let Some(picked) = crate::sys::pick_backup_open(crate::sys::own_window()) {
                                            path = Some(picked);
                                        }
                                    }
                                    ui.label(egui::RichText::new(
                                        path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "belum dipilih".into()),
                                    ).font(font(12.0)).color(pal.dim));
                                });
                                ui.add_space(10.0);
                                ui.label(egui::RichText::new("Password backup").font(font(12.5)).color(pal.dim));
                                ui.add(egui::TextEdit::singleline(&mut password).password(true).desired_width(f32::INFINITY));
                                ui.add_space(14.0);
                                let valid = path.is_some() && !password.is_empty();
                                ui.horizontal(|ui| {
                                    if ui.button("Batal").clicked() {
                                        close = true;
                                    }
                                    if ui.add_enabled(valid, egui::Button::new(egui::RichText::new("Restore (timpa data sekarang)").color(pal.on_accent)).fill(pal.accent)).clicked() {
                                        act = Some(Act::ImportBackup(path.clone().unwrap(), password.clone()));
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::Restore { password, path });
                                }
                            }
                            Dialog::RestoreStaged => {
                                ui.label(egui::RichText::new("Backup siap diterapkan").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(
                                    "Tutup app ini, lalu buka lagi. Saat dibuka, akun/chat dari backup langsung dipakai tanpa scan QR ulang. Data lama disimpan di folder pre-restore-backup.",
                                ).font(font(13.5)).color(pal.dim));
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Nanti saja").clicked() {
                                        close = true;
                                    }
                                    if ui.button("Tutup app sekarang").clicked() {
                                        act = Some(Act::QuitNow);
                                    }
                                });
                                if act.is_none() && !close {
                                    keep = Some(Dialog::RestoreStaged);
                                }
                            }
                            Dialog::Update { status, manifest, mut url_input } => {
                                ui.label(egui::RichText::new("Update WhatsApp Dual").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(format!(
                                    "Versi sekarang: {}. App mengecek update berkala dan memberi tahu kalau ada versi baru; install hanya jalan kalau kamu klik Update. File setup diverifikasi SHA256 dulu sebelum dijalankan, dan data akun/chat tidak disentuh installer.",
                                    crate::update::CURRENT_VERSION
                                )).font(font(13.5)).color(pal.dim));
                                ui.add_space(10.0);
                                ui.label(egui::RichText::new(&status).font(font(13.5)).color(pal.text));
                                if let Some(m) = &manifest {
                                    if !m.notes.trim().is_empty() {
                                        ui.add_space(6.0);
                                        ui.label(egui::RichText::new(&m.notes).font(font(13.0)).color(pal.dim));
                                    }
                                }
                                ui.add_space(12.0);
                                ui.label(egui::RichText::new("URL manifest update (GitHub Releases)").font(font(12.5)).color(pal.dim));
                                ui.add(egui::TextEdit::singleline(&mut url_input)
                                    .hint_text("https://github.com/0xAstrophile/whatsapp-dual/releases/latest/download/update.json")
                                    .desired_width(f32::INFINITY));
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Tutup").clicked() {
                                        close = true;
                                    }
                                    if ui.button("Simpan URL & cek").clicked() {
                                        act = Some(Act::SaveUpdateUrl(url_input.clone()));
                                    }
                                    if ui.button("Cek update").clicked() {
                                        act = Some(Act::CheckUpdate);
                                    }
                                    if let Some(m) = &manifest {
                                        if ui.button(format!("Update ke {}", m.version)).clicked() {
                                            act = Some(Act::DoUpdate(m.clone()));
                                        }
                                    }
                                });
                                // CheckUpdate/SaveUpdateUrl keep the dialog open so
                                // the status line can show progress and the result;
                                // only Tutup (or DoUpdate, replaced by Info) closes it.
                                if !close
                                    && matches!(
                                        act,
                                        None | Some(Act::CheckUpdate)
                                            | Some(Act::SaveUpdateUrl(_))
                                    )
                                {
                                    keep = Some(Dialog::Update { status, manifest, url_input });
                                }
                            }
                            Dialog::Error(message) => {
                                ui.label(egui::RichText::new("Perlu perhatian").font(bold(17.0)).color(pal.text));
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(&message).font(font(13.5)).color(pal.dim));
                                ui.add_space(14.0);
                                if ui.button("OK").clicked() {
                                    close = true;
                                }
                                if !close {
                                    keep = Some(Dialog::Error(message));
                                }
                            }
                        }
                    });
            });

        if close {
            keep = None;
        }
        self.dialog = keep;
        match act {
            Some(Act::Add(label)) => self.add_account(ctx, label),
            Some(Act::Rename(id, label)) => self.rename_account(&id, label),
            Some(Act::Logout(id)) => self.logout_account(ctx, &id),
            Some(Act::Remove(id)) => self.remove_account(ctx, &id),
            Some(Act::ExportBackup(path, password)) => {
                for app in &mut self.apps {
                    app.save_now();
                }
                match crate::vault::export_backup(&self.root, &path, &password) {
                    Ok(n) => {
                        self.dialog = Some(Dialog::Info(format!(
                            "Backup tersimpan: {}\n\n{n} file (registry + session/chats/settings semua akun) terenkripsi password. Cache media tidak ikut. Jaga file + passwordnya; siapa pun yang punya keduanya bisa membuka akunmu.",
                            path.display()
                        )));
                    }
                    Err(e) => {
                        self.dialog = Some(Dialog::Error(format!("Export backup gagal: {e}")));
                    }
                }
            }
            Some(Act::ImportBackup(path, password)) => {
                match crate::vault::stage_restore(&self.root, &path, &password) {
                    Ok(_) => {
                        self.dialog = Some(Dialog::RestoreStaged);
                    }
                    Err(e) => {
                        self.dialog = Some(Dialog::Error(format!(
                            "Restore dibatalkan: {e}"
                        )));
                    }
                }
            }
            Some(Act::CheckUpdate) => {
                if let Some(Dialog::Update { status, .. }) = &mut self.dialog {
                    *status = "Mengecek update\u{2026}".into();
                }
                self.spawn_update_check(ctx);
            }
            Some(Act::SaveUpdateUrl(url)) => {
                match crate::update::save_manifest_url(&self.root, &url) {
                    Ok(()) => {
                        if let Some(Dialog::Update { status, .. }) = &mut self.dialog {
                            *status = "URL disimpan, mengecek update\u{2026}".into();
                        }
                        self.spawn_update_check(ctx);
                    }
                    Err(e) => {
                        self.dialog = Some(Dialog::Error(format!(
                            "Gagal menyimpan URL update: {e}"
                        )));
                    }
                }
            }
            Some(Act::DoUpdate(manifest)) => {
                self.dialog = Some(Dialog::Info(format!(
                    "Mengunduh update {} dan memverifikasi SHA256-nya\u{2026} Installer akan terbuka otomatis kalau file-nya valid. Data akun/chat tetap aman.",
                    manifest.version
                )));
                let slot = self.update_action.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let result = crate::update::download_verified(&manifest).and_then(|path| {
                        crate::update::launch_installer(&path)?;
                        Ok(format!(
                            "Installer update {} sudah dibuka. Ikuti wizard-nya; dia menginstall menimpa versi lama dan tidak menghapus akun/chat. App ini akan ditutup installer.",
                            manifest.version
                        ))
                    });
                    *slot.lock().unwrap() = Some(result);
                    ctx.request_repaint();
                });
            }
            Some(Act::QuitNow) => {
                crate::backend::FORCE_QUIT.store(true, std::sync::atomic::Ordering::SeqCst);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            None => {}
        }
    }
}

impl backend::App for MultiApp {
    fn logic(&mut self, ctx: &egui::Context) {
        if self.registry_error.is_some() {
            return; // fail closed: no account logic/send/logout at all
        }
        let modal = self.dialog.is_some();
        for (i, app) in self.apps.iter_mut().enumerate() {
            app.set_input_blocked(modal && i == self.active);
        }
        // Notification body clicks carry the account id; route them before
        // account logic so the right account/chat is open when drawn.
        // Deferred while an account dialog is open (modal).
        let opens = if modal {
            Vec::new()
        } else {
            std::mem::take(&mut *crate::sys::TOAST_OPENS.lock().unwrap())
        };
        for (account_id, chat) in opens {
            if self.index_of(&account_id).is_some() {
                self.switch_to(ctx, &account_id);
                let active = self.active;
                self.apps[active].open_chat_from_notification(chat);
                crate::sys::TRAY_SHOW.store(true, std::sync::atomic::Ordering::SeqCst);
                ctx.request_repaint();
            } else {
                log::warn!("notification click for unknown account {account_id}");
            }
        }

        // Ctrl+1..Ctrl+9 switches accounts (never while a dialog is open).
        let shortcut = if modal {
            None
        } else {
            ctx.input(|i| {
                if !i.modifiers.ctrl || i.modifiers.shift || i.modifiers.alt {
                    return None;
                }
                [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ]
                .iter()
                .position(|key| i.key_pressed(*key))
            })
        };
        if let Some(index) = shortcut {
            if let Some(app) = self.apps.get(index) {
                let id = app.account_id().clone();
                self.switch_to(ctx, &id);
            }
        }

        // Pause invariant, re-asserted every frame (idempotent): exactly
        // the active account may be connected when the preference is on.
        self.apply_pause_policy();

        // Active account first with a full event budget; background
        // accounts get a smaller budget so history sync cannot starve it.
        let active = self.active;
        self.apps[active].logic_with_budget(ctx, 2000);
        for (i, app) in self.apps.iter_mut().enumerate() {
            if i != active {
                app.logic_with_budget(ctx, 250);
            }
        }

        self.apply_background(ctx, false);
        self.poll_update(ctx);
        if theme::transitioning() {
            ctx.request_repaint();
        }
        if theme::choice() != self.saved_theme {
            self.saved_theme = theme::choice();
            theme::save_choice(&self.root);
            theme::setup_style(ctx);
        }

        let unread: usize = self.apps.iter().map(|a| a.unread_chats()).sum();
        let title = if unread == 0 {
            crate::sys::TITLE.to_string()
        } else {
            format!("({unread}) {}", crate::sys::TITLE)
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        let main = full;

        let modal = self.dialog.is_some() || self.registry_error.is_some();
        if modal && !self.dialog_focus_surrendered {
            // Composer/search focus must not keep receiving keys behind a
            // destructive account dialog.
            ctx.memory_mut(|m| {
                if let Some(focused) = m.focused() {
                    m.surrender_focus(focused);
                }
            });
            self.dialog_focus_surrendered = true;
        }
        if !modal {
            self.dialog_focus_surrendered = false;
        }


        if self.registry_error.is_some() {
            // Fail closed: show why, never a possibly-wrong account.
            let pal = theme::pal(ctx.global_style().visuals.dark_mode);
            ui.painter().rect_filled(main, 0.0, pal.panel);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(main.shrink(32.0)));
            child.label(
                egui::RichText::new("Registry akun gagal dimuat")
                    .font(bold(20.0))
                    .color(pal.text),
            );
            child.add_space(10.0);
            child.label(
                egui::RichText::new(
                    "App sengaja tidak membuka akun mana pun supaya tidak salah akun.                      Periksa folder data (%APPDATA%\\whatsapp-rs), perbaiki accounts.json / folder akun, lalu restart app.",
                )
                .font(font(14.0))
                .color(pal.dim),
            );
        } else if self.dialog.is_some() {
            // Modal: the active app is not drawn/interactive behind the
            // account dialog. Background logic/notifications still run.
            let pal = theme::pal(ctx.global_style().visuals.dark_mode);
            ui.painter().rect_filled(main, 0.0, pal.panel);
        } else {
            let active_id = self.active_id();
            let mut main_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(main)
                    .id_salt(("account", active_id.as_str())),
            );
            main_ui.set_clip_rect(main);
            let active = self.active;
            backend::App::ui(&mut self.apps[active], &mut main_ui);
        }

        if let Some(started) = self.switch_fade {
            let t = started.elapsed().as_secs_f32() / 0.16;
            if t >= 1.0 {
                self.switch_fade = None;
            } else {
                let pal = theme::pal(ctx.global_style().visuals.dark_mode);
                let a = (1.0 - crate::motion::ease_out(t)) * 0.55;
                ui.painter().rect_filled(main, 0.0, pal.panel.gamma_multiply(a));
                ctx.request_repaint();
            }
        }
        if !modal {
            if let Some(pending) = self.drawer_ui(ui, full) {
                self.handle_pending(&ctx, pending);
            }
        }
        if self.dialog.is_none() {
            if let Some(error) = self.registry_error.clone() {
                // Show once at startup; registry_error remains set to keep
                // add/remove disabled even after the dialog is dismissed.
                self.dialog = Some(Dialog::Error(error));
                self.registry_error = Some(String::new());
            }
        }
        self.dialog_ui(&ctx);
    }

    fn on_hide(&mut self) {
        if self.registry_error.is_some() {
            return;
        }
        for app in &mut self.apps {
            backend::App::on_hide(app);
        }
    }

    fn on_exit(&mut self) {
        if self.registry_error.is_some() {
            return;
        }
        for app in &mut self.apps {
            backend::App::on_exit(app);
        }
        if !self.demo && self.registry_error.is_none() {
            let _ = accounts::save_registry(&self.root, &self.registry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_policy_only_active_stays_live() {
        // Preference on: every non-active account pauses.
        assert!(!should_pause(true, 0, 0));
        assert!(should_pause(true, 1, 0));
        assert!(should_pause(true, 0, 1));
        assert!(!should_pause(true, 1, 1));
        assert!(should_pause(true, 8, 3));
        // Preference off: old behavior, nobody pauses.
        assert!(!should_pause(false, 0, 0));
        assert!(!should_pause(false, 1, 0));
        assert!(!should_pause(false, 8, 3));
    }

    #[test]
    fn pause_pref_defaults_on() {
        assert!(parse_pause_pref(b"{\"pause_background\":true}"));
        assert!(!parse_pause_pref(b"{\"pause_background\":false}"));
        assert!(!parse_pause_pref(b"{ \"pause_background\" : false }"));
        assert!(parse_pause_pref(b""));
        assert!(parse_pause_pref(b"not json"));
        assert!(parse_pause_pref(b"{}"));
    }
}
