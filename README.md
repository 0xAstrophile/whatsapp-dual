# WhatsApp Dual

A lightweight native Rust WhatsApp client for Windows with dual-account support in a single window.

WhatsApp Dual is a fork of [Whatsapp-rs](https://github.com/Daniel-Geron/Whatsapp-rs) v0.2.8. It is built with Rust and egui, renders on the CPU into a plain Win32 window, and does not use Electron, WebView, or a browser engine. With two accounts signed in, it has been observed using about 38 MB of RAM on a low-spec Windows laptop.

## Features

- Multiple WhatsApp accounts in one window, with an account rail and per-account unread badges
- Background accounts stay connected and notify; clicking a notification opens the right account and chat
- Per-account sessions, chats, drafts, search, filters, settings, and caches
- Chats and groups, media, voice notes, polls, stickers, reactions, replies, editing, forwarding, and search
- Windows notifications, tray/background mode, themes, zoom, and keyboard shortcuts
- Per-user installer with Desktop and Start Menu shortcuts and an uninstaller; no administrator rights required

## Status

The dual-account client is working on Windows 10/11 x64. Local data protection with Windows DPAPI, password-encrypted backup/restore, and one-click updates from GitHub Releases are in development and will be published here when ready.

## Disclaimer

This is an unofficial client. It is not affiliated with WhatsApp or Meta. Using unofficial clients may violate WhatsApp's Terms of Service and can result in account restrictions or bans. Test with a spare number first.

## License

MIT. Based on Whatsapp-rs by Daniel Geron; see the upstream repository for the original license and attribution.
