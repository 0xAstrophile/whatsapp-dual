//! Small Windows bits: file picker, notifications ("toasts"), single instance.

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow};

pub const TITLE: &str = "WhatsApp-rs";
/// Name Windows shows as the toast sender. The AUMID stays the historical one
/// so existing Windows notification settings keep applying.
pub const NOTIFY_NAME: &str = "WhatsApp Dual";
const AUMID: &str = "whatsapp-rs.Messages";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Picks files with the standard Windows "Open" dialog (blocking; call off the UI thread).
/// Our own top-level window (as an integer, so it can cross threads), or 0.
pub fn own_window() -> usize {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(h, &mut pid);
            if pid == std::process::id() && IsWindowVisible(h) != 0 {
                *(out as *mut usize) = h as usize;
                return 0;
            }
        }
        1
    }
    let mut found = 0usize;
    unsafe {
        EnumWindows(Some(each), &mut found as *mut usize as LPARAM);
    }
    found
}

/// The Open dialog, owned by `owner` (from [`own_window`]) so it opens on top of the app
/// instead of somewhere behind it.
pub fn pick_files(owner: usize) -> Vec<std::path::PathBuf> {
    open_dialog(
        owner,
        "Send files",
        "All files\0*.*\0Photos\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0Documents\0*.pdf;*.doc;*.docx;*.xls;*.xlsx;*.ppt;*.pptx;*.txt;*.zip\0\0",
        true,
    )
}

/// Picks an existing WhatsApp Dual backup file to restore.
pub fn pick_backup_open(owner: usize) -> Option<std::path::PathBuf> {
    open_dialog(
        owner,
        "Pilih file backup WhatsApp Dual",
        "Backup WhatsApp Dual\0*.wadual\0All files\0*.*\0\0",
        false,
    )
    .into_iter()
    .next()
}

/// Picks where to write a WhatsApp Dual backup (Save dialog).
pub fn pick_backup_save(owner: usize, default_name: &str) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buf = vec![0u16; 32768];
    let name = wide(default_name);
    let n = name.len().min(buf.len());
    buf[..n].copy_from_slice(&name[..n]);
    let filter: Vec<u16> = "Backup WhatsApp Dual\0*.wadual\0All files\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("Simpan backup WhatsApp Dual");
    let ext = wide("wadual");
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner as _;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = ext.as_ptr();
        ofn.Flags = OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let parts: Vec<String> = buf
        .split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    parts.into_iter().next().map(std::path::PathBuf::from)
}

/// Picks one sound file for notifications.
pub fn pick_sound(owner: usize) -> Option<std::path::PathBuf> {
    open_dialog(owner, "Notification sound", "Sounds\0*.wav;*.mp3;*.wma;*.m4a\0All files\0*.*\0\0", false).into_iter().next()
}

fn open_dialog(owner: usize, title: &str, filter: &str, multi: bool) -> Vec<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buf = vec![0u16; 32768];
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title = wide(title);
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner as _;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR | if multi { OFN_ALLOWMULTISELECT } else { 0 };
        if GetOpenFileNameW(&mut ofn) == 0 {
            return vec![];
        }
    }
    // single file: "C:\dir\file.txt\0"; several: "C:\dir\0a.txt\0b.txt\0\0"
    let parts: Vec<String> = buf.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
    match parts.len() {
        0 => vec![],
        1 => vec![parts[0].clone().into()],
        _ => {
            let dir = std::path::PathBuf::from(&parts[0]);
            parts[1..].iter().map(|f| dir.join(f)).collect()
        }
    }
}

/// Plays a sound file (WAV, MP3, WMA…) once, in the background, through Windows' MCI.
pub fn play_sound(path: &std::path::Path) {
    use windows_sys::Win32::Media::Multimedia::mciSendStringW;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let alias = format!("wsnd{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let path = path.display().to_string().replace('"', "");
    std::thread::spawn(move || {
        let send = |cmd: String| unsafe { mciSendStringW(wide(&cmd).as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut()) };
        if send(format!("open \"{path}\" type mpegvideo alias {alias}")) == 0 {
            send(format!("play {alias} wait"));
            send(format!("close {alias}"));
        }
    });
}

/// Plays the Windows notification sound (for the "Play" button when no custom sound is set).
pub fn play_default_sound() {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
    let name = wide("Notification.Default");
    unsafe {
        PlaySoundW(name.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC);
    }
}

fn set(key: &str, name: Option<&str>, value: &str) {
    let k = wide(key);
    let n = name.map(wide);
    let v = wide(value);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            REG_SZ,
            v.as_ptr() as *const _,
            (v.len() * 2) as u32,
        );
    }
}

/// Registers the notification identity (name + icon) and the `whatsapprs:` link that brings
/// the window back when a notification is clicked.
pub fn register_notifications() {
    // Windows caches toast icons by path, so a redesigned icon gets a new file name.
    let dir = crate::store::data_dir();
    let _ = std::fs::remove_file(dir.join("icon.png"));
    let icon = dir.join("icon-v2.png");
    let (rgba, w, h) = crate::icon::rgba(128);
    let png = crate::icon::png(&rgba, w, h);
    if std::fs::read(&icon).ok().as_deref() != Some(&png[..]) {
        let _ = std::fs::write(&icon, png);
    }
    let key = format!(r"Software\Classes\AppUserModelId\{AUMID}");
    set(&key, Some("DisplayName"), NOTIFY_NAME);
    set(&key, Some("IconUri"), &icon.to_string_lossy());
    if let Ok(exe) = std::env::current_exe() {
        set(r"Software\Classes\whatsapprs", None, "URL:WhatsApp (Rust)");
        set(r"Software\Classes\whatsapprs", Some("URL Protocol"), "");
        set(r"Software\Classes\whatsapprs\shell\open\command", None, &format!("\"{}\" \"%1\"", exe.display()));
        ensure_toast_shortcut(&exe, &icon);
    }
    // Bind this process to the same identity the toasts are addressed to.
    // Without an explicit AUMID *and* a Start-menu shortcut carrying it,
    // Windows treats an unpackaged app's toasts as anonymous: on Ximena's
    // laptop they rendered as a generic "WhatsApp-rs / New notification"
    // card with the sender, message and reply box stripped.
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(
            &HSTRING::from(AUMID),
        );
    }
}

/// Creates/repairs the Start-menu shortcut Windows requires before it will
/// render rich toasts for an unpackaged app: the shortcut must carry
/// `System.AppUserModel.ID` equal to our AUMID. The NSIS installer creates a
/// plain shortcut without that property, so do it here on every start
/// (idempotent; also repairs installs made by older versions).
fn ensure_toast_shortcut(exe: &std::path::Path, icon: &std::path::Path) {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{GUID, Interface, PCWSTR};

    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = std::path::PathBuf::from(appdata)
        .join(r"Microsoft\Windows\Start Menu\Programs\WhatsApp Dual");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let link_path = dir.join("WhatsApp Dual.lnk");
    let r: windows::core::Result<()> = (|| unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(wide(&exe.to_string_lossy()).as_ptr()))?;
        if let Some(parent) = exe.parent() {
            link.SetWorkingDirectory(PCWSTR(wide(&parent.to_string_lossy()).as_ptr()))?;
        }
        link.SetDescription(PCWSTR(wide(NOTIFY_NAME).as_ptr()))?;
        link.SetIconLocation(PCWSTR(wide(&icon.to_string_lossy()).as_ptr()), 0)?;
        // PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid 5.
        let store: IPropertyStore = link.cast()?;
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        // VT_LPWSTR PROPVARIANT built raw (the generated union fields are
        // ManuallyDrop); the string only has to live for the SetValue call,
        // the property store copies it, and nothing here owns it afterwards.
        let aumid = wide(AUMID);
        let mut raw = [0usize; 3];
        raw[0] = 31; // vt = VT_LPWSTR, reserved fields zero
        raw[1] = aumid.as_ptr() as usize;
        let value: PROPVARIANT = std::mem::transmute_copy(&raw);
        store.SetValue(&key, &value)?;
        std::mem::forget(value);
        store.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(PCWSTR(wide(&link_path.to_string_lossy()).as_ptr()), true)?;
        if init.is_ok() {
            CoUninitialize();
        }
        Ok(())
    })();
    if let Err(e) = r {
        log::warn!("notification shortcut: {e}");
    }
}


fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The choices in a notification's "Mute for" list: id, label, seconds (-1 = always).
pub const MUTE_TIMES: [(&str, &str, i64); 5] =
    [("15m", "15 minutes", 15 * 60), ("1h", "1 hour", 3600), ("8h", "8 hours", 8 * 3600), ("1w", "1 week", 7 * 86400), ("always", "Always", -1)];

/// Mutes picked in notifications: account, chat and an id from `MUTE_TIMES`.
/// The UI thread takes them, woken by `TOAST_WAKE`.
pub static TOAST_MUTES: std::sync::Mutex<Vec<(crate::accounts::AccountId, String, String)>> =
    std::sync::Mutex::new(Vec::new());
/// (account, chat) whose notification's "Mark as read" button was clicked.
pub static TOAST_READS: std::sync::Mutex<Vec<(crate::accounts::AccountId, String)>> =
    std::sync::Mutex::new(Vec::new());
/// (account, chat) whose notification body was clicked: open that account/chat.
pub static TOAST_OPENS: std::sync::Mutex<Vec<(crate::accounts::AccountId, String)>> =
    std::sync::Mutex::new(Vec::new());
/// (account, chat, text) typed into a notification's inline reply box.
pub static TOAST_REPLIES: std::sync::Mutex<Vec<(crate::accounts::AccountId, String, String)>> =
    std::sync::Mutex::new(Vec::new());
pub static TOAST_WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// The newest notification of each chat. Windows only reports button clicks while these live.
static TOASTS: std::sync::Mutex<std::collections::BTreeMap<String, ToastNotification>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// What a click on a notification's Mute button picked, if that's what was clicked.
fn picked_mute(args: &windows::core::Ref<windows::core::IInspectable>) -> Option<String> {
    use windows::Foundation::IPropertyValue;
    use windows::UI::Notifications::ToastActivatedEventArgs;
    use windows::core::Interface;
    let a = args.as_ref()?.cast::<ToastActivatedEventArgs>().ok()?;
    if a.Arguments().ok()? != "mute" {
        return None;
    }
    let v = a.UserInput().ok()?.Lookup(&HSTRING::from("time")).ok()?;
    Some(v.cast::<IPropertyValue>().ok()?.GetString().ok()?.to_string())
}

/// Whether this notification button (by its `arguments`) was the one clicked.
fn clicked(args: &windows::core::Ref<windows::core::IInspectable>, what: &str) -> bool {
    use windows::UI::Notifications::ToastActivatedEventArgs;
    use windows::core::Interface;
    args.as_ref().and_then(|a| a.cast::<ToastActivatedEventArgs>().ok()).and_then(|a| a.Arguments().ok()).is_some_and(|a| a == what)
}

/// The text typed into the notification's reply box, if Reply was clicked.
fn picked_reply(args: &windows::core::Ref<windows::core::IInspectable>) -> Option<String> {
    use windows::Foundation::IPropertyValue;
    use windows::UI::Notifications::ToastActivatedEventArgs;
    use windows::core::Interface;
    let a = args.as_ref()?.cast::<ToastActivatedEventArgs>().ok()?;
    if a.Arguments().ok()? != "reply" {
        return None;
    }
    let v = a.UserInput().ok()?.Lookup(&HSTRING::from("reply")).ok()?;
    Some(v.cast::<IPropertyValue>().ok()?.GetString().ok()?.to_string())
}

fn file_uri(path: &std::path::Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:///");
    for c in p.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '/' | ':' | '.' | '-' | '_' | '~' => out.push(c),
            _ => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).bytes() {
                    out += &format!("%{b:02X}");
                }
            }
        }
    }
    out
}

/// Rich toast: sender as the title, message preview as the body, the
/// receiving account as attribution, chat avatar as the app logo when we
/// have one cached, then reply box + Reply / Mute / Mark as read.
/// `level` degrades gracefully: 0 = everything, 1 = reply only,
/// 2 = plain title/body. A fallback still says who wrote what.
fn toast_xml(
    title: &str,
    body: &str,
    attribution: &str,
    avatar: Option<&std::path::Path>,
    sound: bool,
    level: u8,
) -> String {
    let mut x = String::new();
    x += r#"<toast activationType="foreground" arguments="open">"#;
    x += r#"<visual><binding template="ToastGeneric">"#;
    if let Some(a) = avatar {
        x += &format!(
            r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#,
            esc(&file_uri(a))
        );
    }
    x += &format!("<text>{}</text>", esc(title));
    x += &format!("<text>{}</text>", esc(body));
    if !attribution.trim().is_empty() {
        x += &format!(
            r#"<text placement="attribution">{}</text>"#,
            esc(attribution.trim())
        );
    }
    x += "</binding></visual>";
    if level < 2 {
        // Inputs first, then buttons: the canonical order the Windows
        // toast schema examples use.
        x += r#"<actions><input id="reply" type="text" placeHolderContent="Reply…"/>"#;
        if level == 0 {
            x += r#"<input id="time" type="selection" title="Mute this chat for" defaultInput="1h">"#;
            for (id, label, _) in MUTE_TIMES {
                x += &format!(r#"<selection id="{id}" content="{label}"/>"#);
            }
            x += "</input>";
        }
        x += r#"<action content="Reply" arguments="reply" activationType="foreground" hint-inputId="reply"/>"#;
        if level == 0 {
            x += r#"<action content="Mute" arguments="mute" activationType="foreground"/>"#;
        }
        x += r#"<action content="Mark as read" arguments="read" activationType="foreground"/></actions>"#;
    }
    if !sound {
        x += r#"<audio silent="true"/>"#;
    }
    x + "</toast>"
}

/// Shows a message notification, with a list to mute the chat for a while and a button to
/// mark it read. There is one per chat: a newer one replaces the older one.
pub fn notify(
    account_id: &crate::accounts::AccountId,
    account_label: &str,
    title: &str,
    body: &str,
    chat: &str,
    avatar: Option<&std::path::Path>,
    sound: bool,
) {
    let avatar = avatar.filter(|a| a.is_file());
    // Try the rich toast first; if Windows rejects it, degrade step by step
    // instead of failing silently (or, worse, showing a generic card).
    let mut last_err = None;
    for level in 0..=2u8 {
        let x = toast_xml(title, body, account_label, avatar, sound, level);
        match show_toast(account_id, chat, &x) {
            Ok(()) => return,
            Err(e) => {
                log::warn!("notification level {level}: {e}");
                last_err = Some(e);
            }
        }
    }
    if let Some(e) = last_err {
        log::warn!("notification failed entirely: {e}");
    }
}

fn show_toast(
    account_id: &crate::accounts::AccountId,
    chat: &str,
    xml: &str,
) -> windows::core::Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    let jid = chat.to_string();
    let account = account_id.clone();
    toast.Activated(&TypedEventHandler::new(move |_, args| {
        let picked = if let Some(text) = picked_reply(&args) {
            if !text.trim().is_empty() {
                TOAST_REPLIES.lock().unwrap().push((account.clone(), jid.clone(), text));
            }
            true
        } else if let Some(time) = picked_mute(&args) {
            TOAST_MUTES.lock().unwrap().push((account.clone(), jid.clone(), time));
            true
        } else if clicked(&args, "read") {
            TOAST_READS.lock().unwrap().push((account.clone(), jid.clone()));
            true
        } else if clicked(&args, "open") {
            TOAST_OPENS.lock().unwrap().push((account.clone(), jid.clone()));
            TRAY_SHOW.store(true, std::sync::atomic::Ordering::SeqCst);
            true
        } else {
            false
        };
        if let (true, Some(wake)) = (picked, TOAST_WAKE.get()) {
            wake();
        }
        Ok(())
    }))?;
    let key = format!("{}:{}", account_id.as_str(), chat);
    // Group = account (so one account's toasts can be purged on
    // logout/remove); tag = stable hash of the chat, never truncated
    // into a collision with another chat/account.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in chat.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    toast.SetGroup(&HSTRING::from(account_id.as_str()))?;
    toast.SetTag(&HSTRING::from(format!("{h:016x}")))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?;
    if let Ok(setting) = notifier.Setting() {
        // 0 = Enabled; anything else means Windows itself is suppressing
        // banners for this identity, which no XML can fix.
        if setting.0 != 0 {
            log::warn!("notification setting for {AUMID}: {}", setting.0);
        }
    }
    notifier.Show(&toast)?;
    TOASTS.lock().unwrap().insert(key, toast);
    Ok(())
}

/// Drops every queued/live notification for one account (logout/remove), so
/// a stale mute/read/open can never land on another account later.
pub fn purge_toasts(account_id: &crate::accounts::AccountId) {
    TOAST_MUTES.lock().unwrap().retain(|(a, _, _)| a != account_id);
    TOAST_READS.lock().unwrap().retain(|(a, _)| a != account_id);
    TOAST_OPENS.lock().unwrap().retain(|(a, _)| a != account_id);
    TOAST_REPLIES.lock().unwrap().retain(|(a, _, _)| a != account_id);
    let prefix = format!("{}:", account_id.as_str());
    TOASTS.lock().unwrap().retain(|k, _| !k.starts_with(&prefix));
    if let Ok(history) = ToastNotificationManager::History() {
        let _ = history.RemoveGroupWithId(
            &HSTRING::from(account_id.as_str()),
            &HSTRING::from(AUMID),
        );
    }
}

/// The open window; its title may start with an unread count, "(3) WhatsApp-rs".
fn find_main_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowTextW};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let mut buf = [0u16; 256];
        unsafe {
            let n = GetClassNameW(h, buf.as_mut_ptr(), 256);
            if String::from_utf16_lossy(&buf[..n.max(0) as usize]) != "Window Class" {
                return 1;
            }
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 256);
            let t = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if t == TITLE || (t.starts_with('(') && t.ends_with(&format!(") {TITLE}"))) {
                *(out as *mut HWND) = h;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    unsafe {
        EnumWindows(Some(each), &mut found as *mut HWND as LPARAM);
    }
    found
}

/// Single-instance guard. Returns false if another copy is already running (and, with
/// `show`, brings its window to the front, even if it was hidden in the background).
pub fn claim_main_instance(show: bool) -> bool {
    unsafe {
        let name = wide("whatsapp-rs-main-window");
        // the handle is deliberately never closed: it lives as long as the process
        let _ = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS {
            let h = find_main_window();
            if show && !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            return false;
        }
        true
    }
}

/// A file's thumbnail as Explorer shows it (for a video, a frame from it): width, height and
/// top-down BGRA pixels, at least `size` on its longer side when Windows has one that big.
/// Call it on a thread of its own: it sets up a single-threaded COM apartment.
pub fn shell_thumbnail(path: &std::path::Path, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HGDIOBJ};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY};
    unsafe {
        let inited = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = (|| {
            let p = windows::core::HSTRING::from(path.as_os_str());
            let f: IShellItemImageFactory = SHCreateItemFromParsingName(&p, None).ok()?;
            let bmp = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK).ok()?;
            let mut info = BITMAP::default();
            GetObjectW(HGDIOBJ(bmp.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut info as *mut BITMAP as *mut _));
            let (w, h) = (info.bmWidth, info.bmHeight.abs());
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut px = vec![0u8; (w.max(0) * h * 4) as usize];
            let dc = CreateCompatibleDC(None);
            let n = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            (n > 0 && w > 0 && h > 0).then_some((w as u32, h as u32, px))
        })();
        if inited {
            CoUninitialize();
        }
        r
    }
}

// ------------------------------------------------------------------ running in the background

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Starts the app hidden (`--background`) when you sign in to Windows, or stops doing so.
pub fn set_autostart(on: bool) {
    use windows_sys::Win32::System::Registry::RegDeleteKeyValueW;
    if on {
        if let Ok(exe) = std::env::current_exe() {
            set(RUN_KEY, Some(TITLE), &format!("\"{}\" --background", exe.display()));
        }
    } else {
        let (k, n) = (wide(RUN_KEY), wide(TITLE));
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr());
        }
    }
}

/// Set by the tray icon: show the window again / quit the app. The UI thread takes them.
pub static TRAY_SHOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static TRAY_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The tray icon's hidden window (0 = no icon), and what wakes the UI thread.
static TRAY_HWND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Desired tray state; checked again once the tray thread is up, so a fast
/// on→off toggle cannot leave a stale icon behind.
static TRAY_DESIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TRAY_WAKE: std::sync::Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> = std::sync::Mutex::new(None);

const WM_TRAY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1;
const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;
const CMD_UNMUTE: usize = 3;
/// The first of `QUIET_TIMES`; the rest follow.
const CMD_QUIET: usize = 10;

/// The tray menu's ways to mute all notifications: label and seconds (-1 = until unmuted).
const QUIET_TIMES: [(&str, i64); 5] =
    [("Mute for 30 minutes", 30 * 60), ("Mute for 1 hour", 3600), ("Mute for 3 hours", 3 * 3600), ("Mute for 8 hours", 8 * 3600), ("Mute until I unmute", -1)];

/// All notifications are muted until then (unix seconds; -1 = until unmuted, 0 = not muted).
/// Set by the tray menu and by `set_quiet`; the UI thread keeps it in the settings.
pub static QUIET_UNTIL: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Tells the tray icon's window that `QUIET_UNTIL` changed.
const WM_QUIET: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 2;

/// Mutes all notifications until then, or unmutes them (0).
pub fn set_quiet(until: i64) {
    use std::sync::atomic::Ordering;
    QUIET_UNTIL.store(until, Ordering::SeqCst);
    let hwnd = TRAY_HWND.load(Ordering::SeqCst);
    if hwnd > 1 {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd as _, WM_QUIET, 0, 0);
        }
    }
}

/// "muted" or "muted until 14:30" while all notifications are muted.
pub fn quiet_label() -> Option<String> {
    quiet_text(QUIET_UNTIL.load(std::sync::atomic::Ordering::SeqCst), chrono::Local::now())
}

fn quiet_text(until: i64, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    use chrono::TimeZone;
    if until == -1 {
        return Some("muted".into());
    }
    if until <= now.timestamp() {
        return None;
    }
    let t = chrono::Local.timestamp_opt(until, 0).single()?;
    Some(format!("muted until {}", t.format("%H:%M")))
}

/// The tray icon's tooltip says whether notifications are muted, also once the time is up.
unsafe fn tray_tip(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::Shell::{NIF_TIP, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
    unsafe {
        let mut d: NOTIFYICONDATAW = std::mem::zeroed();
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd;
        d.uID = 1;
        d.uFlags = NIF_TIP;
        fill_tip(&mut d);
        Shell_NotifyIconW(NIM_MODIFY, &d);
        KillTimer(hwnd, 1);
        let left = QUIET_UNTIL.load(std::sync::atomic::Ordering::SeqCst) - chrono::Local::now().timestamp();
        if left > 0 {
            // at most an hour at a time: the PC may sleep in between
            SetTimer(hwnd, 1, (left.min(3600) as u32 + 1) * 1000, None);
        }
    }
}

fn fill_tip(d: &mut windows_sys::Win32::UI::Shell::NOTIFYICONDATAW) {
    let tip = match quiet_label() {
        Some(q) => format!("{TITLE} ({q})"),
        None => TITLE.to_string(),
    };
    for (i, c) in tip.encode_utf16().take(d.szTip.len() - 1).enumerate() {
        d.szTip[i] = c;
    }
}

/// Shows or removes the notification-area icon. Clicking it opens the window; right-click
/// offers Open, muting all notifications for a while, and Quit. It runs its own little window and message loop on a thread.
pub fn tray(on: bool, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    TRAY_DESIRED.store(on, Ordering::SeqCst);
    *TRAY_WAKE.lock().unwrap() = Some(wake);
    let hwnd = TRAY_HWND.load(Ordering::SeqCst);
    if on && hwnd == 0 {
        TRAY_HWND.store(1, Ordering::SeqCst); // starting
        let _ = std::thread::Builder::new().name("tray".into()).spawn(tray_thread);
    } else if !on && hwnd > 1 {
        unsafe {
            PostMessageW(hwnd as _, WM_CLOSE, 0, 0);
        }
    }
}

/// Removes the tray icon right away (before the process exits, so no stale icon is left).
pub fn tray_remove() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE};
    TRAY_DESIRED.store(false, std::sync::atomic::Ordering::SeqCst);
    let hwnd = TRAY_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if hwnd > 1 {
        unsafe {
            SendMessageW(hwnd as _, WM_CLOSE, 0, 0);
        }
    }
}

fn tray_wake() {
    if let Some(w) = TRAY_WAKE.lock().unwrap().as_ref() {
        w();
    }
}

fn tray_icon_data(hwnd: windows_sys::Win32::Foundation::HWND) -> windows_sys::Win32::UI::Shell::NOTIFYICONDATAW {
    use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, GetSystemMetrics, LR_DEFAULTCOLOR, SM_CXSMICON};
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let (rgba, w, h) = crate::icon::rgba(size as usize);
    let png = crate::icon::png(&rgba, w, h);
    let icon = unsafe { CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, size, size, LR_DEFAULTCOLOR) };
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon;
    fill_tip(&mut d);
    d
}

static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "system" fn tray_proc(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wp: usize, lp: isize) -> isize {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Shell::{NIM_ADD, NIM_DELETE, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        if msg == TASKBAR_CREATED.load(Ordering::Relaxed) && msg != 0 {
            // Explorer restarted: put the icon back
            let d = tray_icon_data(hwnd);
            Shell_NotifyIconW(NIM_ADD, &d);
            return 0;
        }
        match msg {
            WM_TRAY => {
                match (lp & 0xffff) as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        TRAY_SHOW.store(true, Ordering::SeqCst);
                        tray_wake();
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let menu = CreatePopupMenu();
                        let open = wide("Open WhatsApp-rs");
                        let quit = wide("Quit");
                        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        if let Some(q) = quiet_label() {
                            AppendMenuW(menu, MF_STRING, CMD_UNMUTE, wide(&format!("Unmute notifications ({q})")).as_ptr());
                        }
                        for (i, (label, _)) in QUIET_TIMES.iter().enumerate() {
                            AppendMenuW(menu, MF_STRING, CMD_QUIET + i, wide(label).as_ptr());
                        }
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(menu, MF_STRING, CMD_QUIT, quit.as_ptr());
                        SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        // needed so the menu closes when you click elsewhere
                        SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
                        DestroyMenu(menu);
                        match cmd as usize {
                            CMD_OPEN => TRAY_SHOW.store(true, Ordering::SeqCst),
                            CMD_QUIT => TRAY_QUIT.store(true, Ordering::SeqCst),
                            CMD_UNMUTE => set_quiet(0),
                            c if c >= CMD_QUIET && c - CMD_QUIET < QUIET_TIMES.len() => {
                                let secs = QUIET_TIMES[c - CMD_QUIET].1;
                                set_quiet(if secs < 0 { -1 } else { chrono::Local::now().timestamp() + secs });
                            }
                            _ => {}
                        }
                        tray_wake();
                    }
                    _ => {}
                }
                0
            }
            WM_QUIET | WM_TIMER => {
                tray_tip(hwnd);
                0
            }
            WM_CLOSE => {
                let d = tray_icon_data(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &d);
                DestroyIcon(d.hIcon);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                TRAY_HWND.store(0, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn tray_thread() {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{NIM_ADD, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let class = wide("whatsapp-rs-tray");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(tray_proc);
        wc.hInstance = inst;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let tc = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(tc.as_ptr()), Ordering::Relaxed);
        let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        if hwnd.is_null() {
            TRAY_HWND.store(0, Ordering::SeqCst);
            return;
        }
        TRAY_HWND.store(hwnd as usize, Ordering::SeqCst);
        if !TRAY_DESIRED.load(Ordering::SeqCst) {
            // Turned off again while this thread was starting.
            DestroyWindow(hwnd);
            return;
        }
        let d = tray_icon_data(hwnd);
        Shell_NotifyIconW(NIM_ADD, &d);
        tray_tip(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_time_shows_until_it_is_over() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 1, 5, 23, 45, 0).unwrap();
        assert_eq!(quiet_text(0, now), None);
        assert_eq!(quiet_text(now.timestamp(), now), None);
        assert_eq!(quiet_text(now.timestamp() + 1800, now).as_deref(), Some("muted until 00:15"));
        assert_eq!(quiet_text(-1, now).as_deref(), Some("muted"));
    }

    #[test]
    fn toast_is_valid_xml() {
        for level in 0..=2u8 {
            let xml = toast_xml(
                "A & B <x>",
                "it's \"fine\"",
                "Akun 1 · +62 812",
                Some(std::path::Path::new(r"C:\Users\A B\avatars\x y.jpg")),
                false,
                level,
            );
            let doc = XmlDocument::new().unwrap();
            doc.LoadXml(&HSTRING::from(xml.clone())).unwrap();
            let count = |tag: &str| {
                doc.GetElementsByTagName(&HSTRING::from(tag)).unwrap().Length().unwrap()
            };
            // Sender, preview and account attribution are always present:
            // a toast must never degrade to a generic "New notification".
            assert!(xml.contains("A &amp; B &lt;x&gt;"), "level {level}: {xml}");
            assert!(xml.contains("Akun 1"), "level {level}: {xml}");
            assert_eq!(count("text"), 3, "level {level}");
            assert_eq!(count("image"), 1, "level {level}");
            match level {
                // Reply + Mute + Mark as read, reply box + mute selection.
                0 => {
                    assert_eq!(count("action"), 3);
                    assert_eq!(count("input"), 2);
                    assert_eq!(count("selection"), 5);
                    assert!(xml.contains(r#"hint-inputId="reply""#));
                }
                1 => {
                    assert_eq!(count("action"), 2);
                    assert_eq!(count("input"), 1);
                }
                _ => {
                    assert_eq!(count("action"), 0);
                    assert_eq!(count("input"), 0);
                }
            }
        }
        assert_eq!(
            file_uri(std::path::Path::new(r"C:\Users\A B\x.jpg")),
            "file:///C:/Users/A%20B/x.jpg"
        );
    }
}
