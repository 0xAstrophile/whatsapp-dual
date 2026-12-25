<div align="center">
  <h1>WhatsApp Dual</h1>
  <p><strong>A lightweight, native WhatsApp client for Windows with dual-account support in a single window, written in Rust.</strong></p>
  <p>No Electron, no WebView, no browser engine, no GPU driver: one small <code>whatsapp.exe</code> that links to your phone the way WhatsApp Web does, and uses about <strong>35 MB of RAM</strong>.</p>

  <p>
    <a href="https://github.com/0xAstrophile/whatsapp-dual/releases/latest"><img src="https://img.shields.io/github/v/release/0xAstrophile/whatsapp-dual?style=flat-square&color=25d366" alt="Latest release"></a>
    <a href="https://github.com/0xAstrophile/whatsapp-dual/releases"><img src="https://img.shields.io/github/downloads/0xAstrophile/whatsapp-dual/total?style=flat-square&color=25d366" alt="Downloads"></a>
    <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-333?style=flat-square" alt="Windows 10 and 11">
    <img src="https://img.shields.io/badge/made%20with-Rust-333?style=flat-square&logo=rust" alt="Made with Rust">
    <a href="LICENSE"><img src="https://img.shields.io/github/license/0xAstrophile/whatsapp-dual?style=flat-square&color=333" alt="License: MIT"></a>
  </p>

  <p>
    <a href="https://github.com/0xAstrophile/whatsapp-dual/releases/latest">Download</a> ·
    <a href="#features">Features</a> ·
    <a href="#building">Build from source</a> ·
    <a href="#your-data">Your data</a> ·
    <a href="#legal">Legal</a>
  </p>
</div>

## Screenshots

![WhatsApp Dual main window](docs/screenshots/screenshot-main.png)

*Clean main view with the hamburger menu; BBM-style D/R status boxes in the chat.*

![Telegram-style drawer](docs/screenshots/screenshot-drawer.png)

*Telegram-style drawer: switch accounts, backup, restore, update, themes, settings.*

![BBM-style status boxes](docs/screenshots/screenshot-bbm.png)

*Delivered and read as blue D and green R boxes, like BBM.*

![Soft Sand theme](docs/screenshots/screenshot-theme-sand.png)

*Soft Sand theme.*

![Mono theme](docs/screenshots/screenshot-theme-mono.png)

*Mono theme.*

![Password-encrypted backup](docs/screenshots/screenshot-backup.png)

*Password-encrypted backup and restore.*

> [!IMPORTANT]
> **Fork: multi-account (dual-account) account switcher.** This fork is based on
> [Daniel-Geron/Whatsapp-rs](https://github.com/Daniel-Geron/Whatsapp-rs) **v0.2.8**
> (commit `3640e6f113e582e15dcc56654081744f621c9e07`, MIT — see [LICENSE](LICENSE)).
> Upstream attribution and license are preserved. Everything below the fork notes
> is upstream's README, updated where the fork changes behaviour.
>
> **What the fork adds**
> - One window with an account rail (left): avatar/initials, label, unread badge,
>   connection dot. Click or **Ctrl+1..Ctrl+9** to switch; right-click an account to
>   rename its label, move it up/down, log it out, or remove it. **+** adds an account
>   (max 9) and shows a fresh QR — existing accounts stay linked and keep receiving
>   messages/notifications in the background.
> - Each account is fully isolated: its own linked-device session, chats, drafts,
>   search/filter, open chat, settings, avatars, stickers, media/audio/preview caches,
>   sounds and log, under `%APPDATA%\whatsapp-rs\accounts\<account-id>\`.
>   `accounts.json` in `%APPDATA%\whatsapp-rs` is the registry (labels, order, active
>   account). Labels must be unique, because they identify accounts in notifications
>   and destructive dialogs.
> - Only the selected, focused account shows as online; background accounts stay
>   offline so your phones keep notifying you. Notification title shows
>   `[label · number]`, and toast mute / mark-as-read / body-click route to the
>   account and chat they came from.
> - Tray mute ("quiet") and background/tray/autostart are process-wide by design:
>   background mode stays on while **any** account has it enabled, so turn it off in
>   every account to disable autostart completely.
> - **Migration:** first run moves the upstream single-account data from
>   `%APPDATA%\whatsapp-rs` into `accounts\default\` by renaming (never deleting,
>   never overwriting). If a legacy file conflicts with an existing destination, or
>   the registry is corrupt/unreadable, the app fails closed with an explanation
>   instead of opening a possibly-wrong account. Corrupt `accounts.json` /
>   `chats.json` / `settings.json` are preserved as `*.corrupt-<timestamp>` backups.
> - **Log out** (per account) unlinks only that account and wipes its local session,
>   chats and caches; if the server logout cannot be confirmed, the app says so —
>   remove the linked device from WhatsApp on the phone in that case.
>   **Remove account** deletes only that account's folder; it does not by itself
>   unlink the device on the phone, so log out first for a clean break.
> - **Local data protection (0.2.8-dual.2):** `accounts.json`, per-account
>   `chats.json` and `settings.json` are stored only as Windows DPAPI blobs
>   (`*.json.dpapi`), decrypted in memory on load. Legacy plaintext files are
>   migrated on first run (verified before the plaintext is removed; failures
>   leave the original untouched and are reported). The session SQLite DB must
>   be plaintext while the app runs (the protocol library opens it directly),
>   so it is decrypted at startup and DPAPI-sealed again on clean shutdown; a
>   crash/power loss while running can leave it plaintext until the next clean
>   exit. Media/avatar/sticker/audio caches and logs remain plaintext.
>   DPAPI is bound to your Windows user: copying the data folder to another
>   PC/user does not give them your accounts, but malware running as you can
>   still read everything while you are logged in. This is at-rest protection,
>   not a guarantee of safety.
> - **Backup / restore (rail buttons):** Export writes one `.wadual` file with
>   the registry plus every account's session/chats/settings, encrypted with
>   your password (PBKDF2-HMAC-SHA256, 600k iterations + AES-256-GCM). Caches
>   are excluded and re-download after restore. Restore validates the password
>   first (wrong password/damaged file changes nothing), stages the data, and
>   applies it on next startup after moving current data aside to
>   `pre-restore-backup-<timestamp>` (never deleted). Moving to a new laptop
>   therefore needs no QR re-scan. Whoever has the backup file **and** its
>   password has your accounts — guard both.
> - **Updates (rail button, never silent):** the app periodically checks
>   `update.json` from the latest GitHub Release of
>   [0xAstrophile/whatsapp-dual](https://github.com/0xAstrophile/whatsapp-dual)
>   and notifies you when a newer version exists. Nothing downloads or
>   installs until you click **Update**; the setup file must then match the
>   manifest SHA256 exactly or it is discarded. The installer overwrites the
>   program only and never touches `%APPDATA%\whatsapp-rs`, so accounts and
>   chats survive. Endpoint can be overridden in the Update dialog,
>   `update-config.json`, or `WHATSAPP_DUAL_UPDATE_URL`.
> - Still **unofficial**: account restriction/ban risk applies to **each** linked
>   number. Test first with a spare/secondary number, not your main numbers.
>   Calls, status and channels are still unavailable (upstream v0.2.8 has none).
>   Binaries built from this fork are **unsigned** unless you sign them yourself,
>   so Windows SmartScreen warnings are expected.
>
> **Build (Windows):** `\.\build.ps1` (release), `\.\build.ps1 -Dist`,
> `\.\build.ps1 test`, `\.\build.ps1 check`, `\.\build.ps1 vendor` (only create
> `vendor\`). The GitHub Actions workflow in `.github/workflows/windows.yml`
> vendors the patched crates, format-checks the fork's new files, runs tests,
> builds `whatsapp.exe`, packages the NSIS installer, generates `update.json`
> with the installer's SHA256, and publishes both as the
> `v0.2.8-dual.2` GitHub Release (pushes to `main` and manual runs only;
> pull requests only build and upload an artifact).
>

> [!WARNING]
> **This is an unofficial client.** It is not made, endorsed or supported by WhatsApp or Meta. WhatsApp's Terms of Service don't allow unofficial clients, so using it may get your account restricted or banned. Read [Legal](#legal) before you use it, and use it at your own risk.

## Why

- **Small and fast.** It starts instantly and idles at a few tens of MB. A WhatsApp Web tab or the official desktop app typically uses several hundred.
- **Everything you use every day:** chats and groups, voice messages, polls, stickers, reactions, replies, photos and files, search, contact and group info, all synced with your phone.
- **Things the official apps don't do:** unlimited pinned chats in your own order, and hidden chats that never notify you.
- **Private.** Your messages stay end-to-end encrypted and are stored only on your own computer. There is no server, account, telemetry or analytics of any kind.

It draws its UI with [egui](https://github.com/emilk/egui) through a small CPU rasterizer into a plain Win32 window. The protocol (pairing, Signal end-to-end encryption, history sync, media) comes from the open-source [`whatsapp-rust`](https://github.com/oxidezap/whatsapp-rust) library.

## Features

**Chatting**
- **Conversations:** bubbles with the time and BBM-style clock/check/D/R status boxes, sender names in group colors, date separators, quoted replies (click one to jump to the original), reactions, *Edited* labels, deleted messages, forwarded messages, large emoji-only messages, color emoji (also inside Hebrew/Arabic text), clickable links with preview cards (title, description and picture), and a preview of a link you're typing that goes out with the message, like on the phone.
- **Send:** text (Enter sends, Shift+Enter adds a line), emoji, **reply** (double-click a message or right-click → Reply), **react**, **edit** (your messages, 15 minutes), **delete for everyone**, and **photos and files**: the **+** button, **Ctrl+V** (a copied image or screenshot, or files copied in Explorer) or **drag and drop** onto the window. A preview opens first, where you can add a caption; Enter sends. Photos go as photos, MP4 videos as videos that play in WhatsApp (with a preview frame, length and size), anything else as a document.
- **Voice messages:** play them in the chat with a waveform you can click to jump, and 1× / 1.5× / 2× speed (faster, but not higher-pitched). With the message box empty, the send button becomes a microphone: click it to **record** one, then send (Enter) or throw it away (Esc).
- **Polls:** see the options, live vote counts and who voted (hover an option), and click to vote. **+** → *Poll* creates one, with one or several answers allowed.
- **Stickers:** stickers in chats show as real images (downloaded once and kept in a local cache). The picker next to the emoji button has a **Stickers** tab with your **favorite stickers from the phone**, the ones you sent recently and the ones you got in chats; click one to send it. Right-click a sticker to add it to or remove it from favorites (favorites added here stay on this computer). Animated stickers play when they come into view (for a few seconds, at least once through) and again when you hover them; in the picker they play while hovered.
- **Star and forward:** right-click a message → *Star* (⋯ → *Starred messages* lists them) or *Forward*. The forward window shows what you're sending, searches chats and contacts, works from the keyboard, and can send a note along.
- **Select several messages:** right-click a message → *Select*, then click more (Shift+click picks everything in between) to **forward, delete, star, copy or save** them together. Esc stops.
- **Pinned messages:** right-click a message → *Pin for everyone*. Pinned messages show in a bar at the top of the chat; click it to jump to them.
- **Contacts and places:** shared contacts show as cards (message them or copy the number), and **+** → *Contact* sends one. Locations show a map picture and open in Google Maps.
- **More message types:** business messages with buttons, lists and products, orders, payments, events, group invitations (with a Join button), channel invitations, scheduled calls, call logs, music, sticker packs, round video messages, photos sent as an album and documents with a caption. View-once messages say to open them on your phone. Anything still unsupported says what type it is.
- **Right-to-left text:** Hebrew and Arabic are right-aligned, and mixed Hebrew/English lines are in the right order.
- **Media, inside the app:** photos and videos show sharp in the chat (downloaded in the background, like on the phone; videos over 16 MB wait for a click), and a copy sent in HD replaces the first, smaller one. Click to open photos, stickers, **videos** (with play/pause, a seek bar, Space and ←/→), **GIFs** (on a loop), **PDFs** and text files in a full-window viewer (the mouse wheel zooms photos); music sent as a file plays in the chat like a voice message. Other files open in their own app. Nothing goes to *Downloads* unless you ask (the viewer's download button, or right-click → *Save to Downloads*). Received programs (`.exe`, scripts, shortcuts…) are never run from a click: they're saved and shown in their folder.
- **Emoji:** the picker has all the single-picture emoji (not yet flags or skin tones) in WhatsApp's categories, with tabs to jump between them and a search box (*heart*, *thumbs*, *party*…); the ones you use show first. Or type `:` and a name in the message box (`:joy`) and pick from the suggestions with Tab or Enter.
- **Hover a message** for a react button beside it and a ⌄ in its corner that opens its menu. The reaction bar shows yours highlighted (click it again to take it back), and **+** reacts with any emoji.
- **Keyboard:** Ctrl+1..Ctrl+9 switch account, Ctrl+N new chat, Ctrl+Shift+N new group, Ctrl+E archive, Ctrl+Shift+M mute, Ctrl+Shift+U mark as unread / read, Ctrl+Shift+P pin, Ctrl+I contact info, Esc closes the chat, and **Ctrl+/** lists every shortcut (also in the ⋯ menu). Ctrl+Tab / Ctrl+Shift+Tab (or Ctrl+PageDown / PageUp) go to the next or previous chat, Ctrl+F searches in the open chat and Ctrl+Shift+F everywhere, and ↑ in an empty message box edits your last message.
- **Fast scrolling:** click the mouse wheel in a chat and move the mouse up or down (the further, the faster; click again to stop), or hold the wheel and drag.
- **Selectable text:** drag across a message (Hebrew too), double-click a word (and drag on to add words) or triple-click a paragraph, Shift+click to extend, then Ctrl+C or right-click → *Copy*.

**Your chats**
- **Drafts:** text you haven't sent stays in its chat, shows in the chat list and is kept when you restart.
- **Chat list** like WhatsApp Web: pinned chats on top, unread badges, muted and pinned icons, BBM-style D/R status boxes and a preview of the last message or reaction, *typing…*, an **Archived** folder, the **All / Unread / Groups** filters and search.
- **New chat:** the pencil button next to ⋯ lists your contacts; search by name or number, or start a **new group**.
- **Unlimited pins:** right-click a chat → *Pin chat*. Pins made here are kept on this computer, so there is no limit of 3; chats pinned on your phone show as pinned too. Unpinning one of those also unpins it on the phone. Right-click a pinned chat → *Move up* / *Move down* to put your pins in your own order.
- **Archive and mute:** right-click a chat → *Archive chat* / *Mute notifications* (synced with your phone).
- **Hidden chats:** right-click a chat → *Hide chat*. It leaves the list, its unread count is not shown anywhere, and it never sends a notification. Hidden chats are only on this computer, so your phone is not affected. To see them, open ⋯ → *Hidden chats*; right-click → *Unhide chat* to bring one back.
- **Search** finds chats, contacts you haven't messaged yet and the messages themselves (click a message to jump to it). Type a phone number to start a chat with someone who isn't in your contacts.
- **Online and last seen:** the chat's header says when someone is *online*, or when they were last seen (if they share it).
- **Contact and group info:** click the chat's header. It shows the profile picture, *about* text or group description, recent photos, starred messages, the group's members and admins, and settings: mute, **disappearing messages**, archive, **block / unblock**, **add / remove members** (as an admin) and **exit group**.

**Sync and desktop**
- **Link with a QR code**, like WhatsApp Web (WhatsApp → Linked devices → Link a device). The session is remembered; you only scan once.
- **History sync:** your recent chats and messages come from the phone when you link.
- **Read receipts** are sent when you open a chat (also for messages that came while your PC was asleep or offline), which opens at an *N unread messages* line when you have a lot to catch up on; read state, pins, mutes and archive status stay in sync with your phone.
- **Profile pictures** in full quality, fetched as chats scroll into view and cached for two days.
- **Windows notifications** for new messages, and reactions to yours, while the window is in the background (not for muted, archived or hidden chats). Clicking one brings the window back. You can **mute that chat right from the notification** for 15 minutes, 1 hour, 8 hours, a week or always. Its **Mark as read** button marks the chat read everywhere, your phone included, without opening the app. Choose the **notification sound** in the ⋯ menu: the Windows sound, one of 14 built-in ones or your own `.wav` / `.mp3`. Each chat can also have **its own sound**: right-click it → *Notification sound*, or use the chat's info panel.
- **Background notifications** (optional, ⋯ menu): closing the window keeps the app in the system tray so notifications keep coming, and it starts in the tray when you sign in to Windows. Click the tray icon to reopen it; right-click it to **mute all notifications** for 30 minutes, 1, 3 or 8 hours or until you unmute them, or to quit.
- **Media volume:** a slider in the ⋯ menu for voice messages, audio and videos, separate from notification sounds.
- **Online only while you're here:** contacts see you online while the window is in front, and offline 30 seconds after you switch away, so your phone keeps notifying you as usual.
- **Old media cleans itself up:** videos and files you opened in the app are kept for 30 days after you last opened them (2 GB at most). Your *Downloads* folder is never touched.
- **Unread count in the window title**, e.g. *(3) WhatsApp* (muted, archived and hidden chats don't count).
- **Light, dark or the same as Windows** (⋯ menu), with WhatsApp's colors.
- **Zoom:** Ctrl + / Ctrl − / Ctrl 0, or *Zoom* in the ⋯ menu, makes everything larger or smaller (60–200%); it's remembered.
- Only one window runs; starting it again brings the open one to the front.

Not yet: voice/video calls, status updates, channels, and linking by phone number instead of QR. (Fork: multiple accounts in one window — see the fork notes at the top.)

## Download

Get `WhatsApp-Dual-Setup-MSVC-v2.exe` from the [latest release](https://github.com/0xAstrophile/whatsapp-dual/releases/latest) (Windows 10/11, x64). The installer is per-user (no administrator rights), creates Desktop and Start Menu shortcuts with the app icon, and never touches your account data in `%APPDATA%\whatsapp-rs`, so installing over an older version keeps every account signed in. The binary is unsigned, so Windows SmartScreen may warn: choose **More info → Run anyway** only if you trust this repository. Then scan the QR code from inside WhatsApp on your phone (⋮ or Settings → Linked devices → Link a device) for the first account, and use **+** on the left rail for the second. The phone's camera app can't read the QR code.

## Building

```powershell
.\build.ps1             # builds target\release\whatsapp.exe (a minute or two)
.\build.ps1 -Dist       # fully optimised: target\dist\whatsapp.exe (about 6 minutes)
.\build.ps1 test        # unit tests (dev profile)
.\build.ps1 check       # compiler check only
.\build.ps1 vendor      # only create vendor\ (patched crates)
.\target\release\whatsapp.exe
.\target\release\whatsapp.exe --demo   # made-up chats, no phone needed
```

`build.ps1` needs Rust and the MSVC C++ build tools. `rust-toolchain.toml` pins stable Rust with the `x86_64-pc-windows-msvc` target (plus rustfmt/clippy), because the protocol library's crypto doesn't build with the GNU one. Cargo runs with `--locked`. It also downloads two libraries (checksum-checked) into `vendor\` and changes them a little: the protocol library ([whatsapp-rust](https://crates.io/crates/whatsapp-rust) 0.8.0) gets [one small function](patches/whatsapp-rust-pdo.rs), for asking the phone to re-upload favorite stickers whose links have expired, and the GUI library ([egui](https://crates.io/crates/egui) 0.38.0) gets [text boxes](patches/egui-text.rs) where the mouse works in Hebrew and a double-click selects one word.

Other flags: `--open <name>` opens a chat at startup, and `--theme light|dark|system` overrides the theme for one run. `--demo --notify` shows one made-up notification, `--demo --missed` delivers two messages as if they came while the computer was offline, and `--demo --live` sends made-up messages every 0.7 s, for testing; add `--history` to also get older messages arriving above, and `--jump <text>` to jump to a message after a few seconds. `--english` leaves the Hebrew demo chat out (the README screenshots use it).

## Your data

Everything stays in `%APPDATA%\whatsapp-rs`. The fork keeps a registry there and
one folder per account:

| File | What it is |
|---|---|
| `accounts.json.dpapi` | account registry (ids, labels, order, active account), DPAPI-encrypted |
| `accounts\<account-id>\session-*.db` | that account's linked-device session (encryption keys); DPAPI-sealed as `*.db.dpapi` while the app is closed |
| `accounts\<account-id>\chats.json.dpapi` | that account's chats, contacts and newest 1,500 messages per chat, DPAPI-encrypted |
| `accounts\<account-id>\settings.json.dpapi` | that account's theme, notifications, sounds, volume, zoom, DPAPI-encrypted |
| `accounts\<account-id>\avatars\`, `stickers\`, `audio\`, `media\`, `previews\` | that account's caches |
| `accounts\<account-id>\sounds\`, `preset-sounds\` | that account's notification sounds |
| `accounts\<account-id>\account.log` | small per-account diagnostic log (rotated) |
| `whatsapp.log` | process-wide warnings (fresh each run) |

`WHATSAPP_RS_DATA_DIR` overrides the root folder (tests/portable use).
Registry, chats and settings are DPAPI-encrypted at rest and the session
databases are DPAPI-sealed on clean shutdown (see the fork notes at the top
for the exact limits); caches and logs remain plaintext. Use the rail's
**Backup** button for a password-encrypted `.wadual` export you can restore
on another PC without re-scanning QR codes.

**Log out** (account rail right-click, or the ⋯ menu) unlinks only that account
and deletes its session, chats and caches. **Remove account** deletes only that
account's folder. Removing this computer under *Linked devices* on the phone does
the same as logout the next time that account connects.

## How it stays small

- **UI:** egui, an immediate-mode GUI. It repaints only when something changes.
- **Rendering:** `src/raster.rs` is a small CPU triangle rasterizer that draws egui's meshes into the window through GDI ([softbuffer](https://github.com/rust-windowing/softbuffer)). No OpenGL, Direct3D or WebView is loaded.
- **Fonts:** Segoe UI, Segoe UI Emoji and Segoe Fluent Icons come from `C:\Windows\Fonts` instead of being bundled. Emoji are drawn **in color** from Segoe UI Emoji (egui's `color_fonts` feature).
- **Network:** `whatsapp-rust` on a two-thread Tokio runtime. History sync is decoded off the UI thread.
- **Messages:** only the newest 120 messages of the open chat are laid out ("Load earlier messages" shows more), and only visible chat list rows are drawn.

## Code

| File | Purpose |
|---|---|
| `src/net.rs` | the connection: runs the protocol library, turns its events into plain values for the UI, runs sends, downloads, receipts |
| `src/kinds.rs` | reads the less common message types: contacts, locations, business messages, invitations and more |
| `src/store.rs` | local chats, contacts and messages, saved as JSON |
| `src/app.rs` | one account's window: QR screen, chat list, conversation, composer, photo viewer |
| `src/multi.rs` | fork: one-window account switcher (rail, add/rename/logout/remove, routing) |
| `src/accounts.rs` | fork: account registry, per-account folders, legacy migration |
| `src/vault.rs` | fork: DPAPI at-rest protection and password-encrypted backup/restore |
| `src/update.rs` | fork: one-click update check/download with SHA256 verification |
| `src/links.rs` | finding links in text, fetching link previews |
| `src/media.rs` | image decoding, thumbnails, download paths |
| `src/audio.rs` | voice messages: microphone recording, Opus encoding and decoding, playback |
| `src/sounds.rs` | the built-in notification sounds, synthesized in code |
| `src/sys.rs` | Windows bits: file picker, notifications, tray icon, start with Windows, single instance |
| `src/theme.rs` | WhatsApp colors, fonts, egui style |
| `src/bidi.rs` | right-to-left text layout for egui |
| `src/backend.rs`, `src/raster.rs` | the winit + softbuffer runner and the CPU rasterizer |
| `src/demo.rs` | the `--demo` data |

## Legal

- **Not affiliated with WhatsApp or Meta.** WhatsApp-rs is an independent, unofficial project. It is not made, sponsored, endorsed or supported by WhatsApp LLC or Meta Platforms, Inc.
- **Trademarks.** "WhatsApp" is a trademark of WhatsApp LLC. It is used here only to say which service this client connects to. The app's icon is an original drawing (a generic chat bubble, drawn in code); no WhatsApp logos, images, sounds or other assets are included.
- **No WhatsApp code.** This repository contains no code from WhatsApp's apps. It talks to WhatsApp's servers through the independent, MIT-licensed [`whatsapp-rust`](https://github.com/oxidezap/whatsapp-rust) library, which implements the multi-device protocol that WhatsApp Web uses.
- **Terms of Service.** WhatsApp's [Terms of Service](https://www.whatsapp.com/legal/terms-of-service) don't allow accessing the service through unofficial apps. Linking this client is your own decision, and WhatsApp may restrict or ban accounts that use it. Don't use it for spam, bulk or automated messaging.
- **Your data.** Messages are end-to-end encrypted between your phone, your contacts and this computer, and are stored only in `%APPDATA%\whatsapp-rs` (DPAPI-encrypted at rest, with the limits described above). Nothing is sent anywhere else: there are no analytics, telemetry or third-party servers.
- **Fork.** Based on Daniel-Geron/Whatsapp-rs v0.2.8 (commit `3640e6f113e582e15dcc56654081744f621c9e07`), MIT-licensed; upstream copyright/license notices are preserved in [LICENSE](LICENSE). Fork binaries are unsigned unless signed by whoever builds them.
- **No warranty.** The software is provided "as is", under the [MIT License](LICENSE). The authors are not responsible for any loss of data, account restrictions or other damage from using it.
