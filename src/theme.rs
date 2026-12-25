//! Colors, fonts (Windows system fonts) and egui style.

use egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Theme,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

/// Segoe Fluent Icons / Segoe MDL2 Assets code points (ship with Windows).
pub mod icon {
    pub const ADD: &str = "\u{E710}";
    pub const DELETE: &str = "\u{E74D}";
    pub const EDIT: &str = "\u{E70F}";
    pub const CLOSE: &str = "\u{E711}";
    pub const PIN: &str = "\u{E718}";
    pub const COPY: &str = "\u{E8C8}";
    pub const SEARCH: &str = "\u{E721}";
    pub const MORE: &str = "\u{E712}";
    pub const SEND: &str = "\u{E724}";
    pub const EMOJI: &str = "\u{E76E}";
    pub const BACK: &str = "\u{E72B}";
    pub const DOWN: &str = "\u{E70D}";
    pub const UP: &str = "\u{E70E}";
    pub const MUTE: &str = "\u{E74F}";
    pub const BELL: &str = "\u{E767}";
    pub const ARCHIVE: &str = "\u{E7B8}";
    pub const REPLY: &str = "\u{E97A}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const DOC: &str = "\u{E8A5}";
    pub const MIC: &str = "\u{E720}";
    pub const PHOTO: &str = "\u{EB9F}";
    pub const VIDEO: &str = "\u{E714}";
    pub const PLAY: &str = "\u{E768}";
    pub const CONTACT: &str = "\u{E77B}";
    pub const STICKER: &str = "\u{E899}";
    pub const CLOCK: &str = "\u{E823}";
    pub const PEOPLE: &str = "\u{E716}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const PAUSE: &str = "\u{E769}";
    pub const STAR: &str = "\u{E734}";
    pub const STAR_FILL: &str = "\u{E735}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const BLOCK: &str = "\u{E8F8}";
    pub const EXIT: &str = "\u{E7E8}";
    pub const CHECK: &str = "\u{E73E}";
    pub const TIMER: &str = "\u{E916}";
    pub const ADD_PERSON: &str = "\u{E8FA}";
    pub const POLL: &str = "\u{E9D2}";
    pub const RETRY: &str = "\u{E72C}";
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// chat list / side panels
    pub panel: Color32,
    /// headers and the composer bar
    pub header: Color32,
    /// behind the message bubbles
    pub chat_bg: Color32,
    pub bubble_in: Color32,
    pub bubble_out: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub field: Color32,
    pub tick_read: Color32,
    pub danger: Color32,
    pub quote_bg: Color32,
    pub system: Color32,
    /// account rail background
    pub rail: Color32,
    /// dialog / popup card
    pub window: Color32,
    pub bubble_out_text: Color32,
    pub badge: Color32,
    pub on_badge: Color32,
    /// denser rows (Compact Pro)
    pub compact: bool,
}

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The five looks Ximena picked. `Original` is the pre-existing appearance
/// (follows the per-account system/light/dark setting); the others are fixed
/// flat palettes. Stored globally in `theme.json` at the data root.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeChoice {
    Original,
    Compact,
    Official,
    Mono,
    Sand,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 5] = [
        ThemeChoice::Original,
        ThemeChoice::Compact,
        ThemeChoice::Official,
        ThemeChoice::Mono,
        ThemeChoice::Sand,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::Original => "Original",
            ThemeChoice::Compact => "Compact Pro",
            ThemeChoice::Official => "Official WhatsApp",
            ThemeChoice::Mono => "Mono",
            ThemeChoice::Sand => "Soft Sand",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ThemeChoice::Original => "original",
            ThemeChoice::Compact => "compact",
            ThemeChoice::Official => "official",
            ThemeChoice::Mono => "mono",
            ThemeChoice::Sand => "sand",
        }
    }
    pub fn from_key(k: &str) -> ThemeChoice {
        ThemeChoice::ALL.into_iter().find(|c| c.key() == k).unwrap_or(ThemeChoice::Original)
    }
    /// Fixed brightness for the named themes; `None` = Original follows the
    /// account's system/light/dark setting.
    pub fn fixed_dark(self) -> Option<bool> {
        match self {
            ThemeChoice::Original => None,
            ThemeChoice::Compact | ThemeChoice::Official => Some(true),
            ThemeChoice::Mono | ThemeChoice::Sand => Some(false),
        }
    }
}

static CHOICE: AtomicU8 = AtomicU8::new(0);
static LAST_DARK: AtomicU8 = AtomicU8::new(1);
/// Palette crossfade on theme change: (from, started). 180 ms ease-out,
/// flat colors only; skipped entirely when motion is off.
static FADE: Mutex<Option<(Pal, Instant)>> = Mutex::new(None);

pub fn choice() -> ThemeChoice {
    ThemeChoice::ALL[(CHOICE.load(Ordering::Relaxed) as usize).min(4)]
}

/// Switch theme, crossfading the palette. Returns true if it changed.
pub fn set_choice(next: ThemeChoice) -> bool {
    if choice() == next {
        return false;
    }
    if crate::motion::enabled() {
        let from = pal(LAST_DARK.load(Ordering::Relaxed) != 0);
        *FADE.lock().unwrap() = Some((from, Instant::now()));
    }
    CHOICE.store(next as u8, Ordering::Relaxed);
    true
}

/// Set without animation (startup / restore).
pub fn set_choice_instant(next: ThemeChoice) {
    CHOICE.store(next as u8, Ordering::Relaxed);
    *FADE.lock().unwrap() = None;
}

pub fn transitioning() -> bool {
    FADE.lock().unwrap().is_some()
}

/// Load the global choice from `<root>/theme.json` (DPAPI-sealed like the
/// other settings). Missing/corrupt = Original.
pub fn load_choice(root: &std::path::Path) {
    if let Ok(Some(bytes)) = crate::vault::read_secure(&root.join("theme.json")) {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(k) = v.get("theme").and_then(|t| t.as_str()) {
                set_choice_instant(ThemeChoice::from_key(k));
                return;
            }
        }
    }
    set_choice_instant(ThemeChoice::Original);
}

pub fn save_choice(root: &std::path::Path) {
    let bytes = serde_json::json!({ "theme": choice().key() }).to_string();
    let _ = crate::vault::write_secure(&root.join("theme.json"), bytes.as_bytes());
}

fn original_pal(dark: bool) -> Pal {
    if dark {
        Pal {
            dark,
            panel: hex(0x111b21),
            header: hex(0x202c33),
            chat_bg: hex(0x0b141a),
            bubble_in: hex(0x202c33),
            bubble_out: hex(0x005c4b),
            line: hex(0x222d34),
            text: hex(0xe9edef),
            dim: hex(0x8696a0),
            accent: hex(0x00a884),
            on_accent: hex(0x111b21),
            hover: hex(0x202c33),
            selected: hex(0x2a3942),
            field: hex(0x202c33),
            tick_read: hex(0x53bdeb),
            danger: hex(0xf15c6d),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 70),
            system: hex(0x182229),
            rail: hex(0x202c33),
            window: hex(0x233138),
            bubble_out_text: hex(0xe9edef),
            badge: hex(0x00a884),
            on_badge: hex(0x111b21),
            compact: false,
        }
    } else {
        Pal {
            dark,
            panel: hex(0xffffff),
            header: hex(0xf0f2f5),
            chat_bg: hex(0xefeae2),
            bubble_in: hex(0xffffff),
            bubble_out: hex(0xd9fdd3),
            line: hex(0xe9edef),
            text: hex(0x111b21),
            dim: hex(0x667781),
            accent: hex(0x00a884),
            on_accent: hex(0xffffff),
            hover: hex(0xf5f6f6),
            selected: hex(0xf0f2f5),
            field: hex(0xf0f2f5),
            tick_read: hex(0x53bdeb),
            danger: hex(0xea0038),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 16),
            system: hex(0xffffff),
            rail: hex(0xf0f2f5),
            window: hex(0xffffff),
            bubble_out_text: hex(0x111b21),
            badge: hex(0x00a884),
            on_badge: hex(0xffffff),
            compact: false,
        }
    }
}

fn named_pal(c: ThemeChoice) -> Pal {
    match c {
        // Telegram-like slate blue, denser rows.
        ThemeChoice::Compact => Pal {
            dark: true,
            panel: hex(0x17212b),
            header: hex(0x17212b),
            chat_bg: hex(0x0e1621),
            bubble_in: hex(0x182533),
            bubble_out: hex(0x2b5278),
            line: hex(0x232e3a),
            text: hex(0xe6edf3),
            dim: hex(0x7f91a4),
            accent: hex(0x2ea6ff),
            on_accent: hex(0xffffff),
            hover: hex(0x1e2a38),
            selected: hex(0x2b5278),
            field: hex(0x1e2a38),
            tick_read: hex(0x53bdeb),
            danger: hex(0xf15c6d),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 70),
            system: hex(0x182533),
            rail: hex(0x0e1621),
            window: hex(0x1e2a38),
            bubble_out_text: hex(0xe6edf3),
            badge: hex(0x2ea6ff),
            on_badge: hex(0xffffff),
            compact: true,
        },
        // WhatsApp's own dark teal-grey, tidied.
        ThemeChoice::Official => Pal {
            dark: true,
            panel: hex(0x111b21),
            header: hex(0x202c33),
            chat_bg: hex(0x0b141a),
            bubble_in: hex(0x202c33),
            bubble_out: hex(0x005c4b),
            line: hex(0x222d34),
            text: hex(0xe9edef),
            dim: hex(0x8696a0),
            accent: hex(0x00a884),
            on_accent: hex(0xffffff),
            hover: hex(0x202c33),
            selected: hex(0x2a3942),
            field: hex(0x202c33),
            tick_read: hex(0x53bdeb),
            danger: hex(0xf15c6d),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 70),
            system: hex(0x182229),
            rail: hex(0x111b21),
            window: hex(0x233138),
            bubble_out_text: hex(0xe9edef),
            badge: hex(0x00a884),
            on_badge: hex(0x111b21),
            compact: false,
        },
        // Black/white/grey editorial; green only for badge + online.
        ThemeChoice::Mono => Pal {
            dark: false,
            panel: hex(0xffffff),
            header: hex(0xffffff),
            chat_bg: hex(0xfafafa),
            bubble_in: hex(0xf4f4f5),
            bubble_out: hex(0x18181b),
            line: hex(0xe4e4e4),
            text: hex(0x18181b),
            dim: hex(0x71717a),
            accent: hex(0x18181b),
            on_accent: hex(0xffffff),
            hover: hex(0xf4f4f5),
            selected: hex(0xf4f4f5),
            field: hex(0xf4f4f5),
            tick_read: hex(0x53bdeb),
            danger: hex(0xea0038),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 16),
            system: hex(0xffffff),
            rail: hex(0xffffff),
            window: hex(0xffffff),
            bubble_out_text: hex(0xffffff),
            badge: hex(0x25d366),
            on_badge: hex(0xffffff),
            compact: false,
        },
        // Warm cream light, deep green accent.
        ThemeChoice::Sand => Pal {
            dark: false,
            panel: hex(0xfbf8f2),
            header: hex(0xfbf8f2),
            chat_bg: hex(0xf7f3ec),
            bubble_in: hex(0xffffff),
            bubble_out: hex(0xd6e8cb),
            line: hex(0xe7dfd0),
            text: hex(0x2e2a24),
            dim: hex(0x857c6c),
            accent: hex(0x1f6b4a),
            on_accent: hex(0xffffff),
            hover: hex(0xf0e9db),
            selected: hex(0xebf2e4),
            field: hex(0xf0e9db),
            tick_read: hex(0x53bdeb),
            danger: hex(0xc81e3a),
            quote_bg: Color32::from_rgba_unmultiplied(0, 0, 0, 16),
            system: hex(0xfbf8f2),
            rail: hex(0xf2ece2),
            window: hex(0xfbf8f2),
            bubble_out_text: hex(0x2e2a24),
            badge: hex(0x1f6b4a),
            on_badge: hex(0xffffff),
            compact: false,
        },
        ThemeChoice::Original => original_pal(true),
    }
}

fn lerp_pal(a: Pal, b: Pal, t: f32) -> Pal {
    let l = |x: Color32, y: Color32| x.lerp_to_gamma(y, t);
    Pal {
        dark: b.dark,
        panel: l(a.panel, b.panel),
        header: l(a.header, b.header),
        chat_bg: l(a.chat_bg, b.chat_bg),
        bubble_in: l(a.bubble_in, b.bubble_in),
        bubble_out: l(a.bubble_out, b.bubble_out),
        line: l(a.line, b.line),
        text: l(a.text, b.text),
        dim: l(a.dim, b.dim),
        accent: l(a.accent, b.accent),
        on_accent: l(a.on_accent, b.on_accent),
        hover: l(a.hover, b.hover),
        selected: l(a.selected, b.selected),
        field: l(a.field, b.field),
        tick_read: l(a.tick_read, b.tick_read),
        danger: l(a.danger, b.danger),
        quote_bg: l(a.quote_bg, b.quote_bg),
        system: l(a.system, b.system),
        rail: l(a.rail, b.rail),
        window: l(a.window, b.window),
        bubble_out_text: l(a.bubble_out_text, b.bubble_out_text),
        badge: l(a.badge, b.badge),
        on_badge: l(a.on_badge, b.on_badge),
        compact: b.compact,
    }
}

/// Current palette. `dark` is egui's resolved brightness, used only by
/// Original; named themes ignore it. Crossfades for 180 ms after a switch.
pub fn pal(dark: bool) -> Pal {
    LAST_DARK.store(dark as u8, Ordering::Relaxed);
    let target = match choice() {
        ThemeChoice::Original => original_pal(dark),
        c => named_pal(c),
    };
    let mut fade = FADE.lock().unwrap();
    if let Some((from, started)) = *fade {
        let t = started.elapsed().as_secs_f32() / 0.18;
        if t >= 1.0 {
            *fade = None;
        } else {
            return lerp_pal(from, target, crate::motion::ease_out(t));
        }
    }
    target
}

/// Colors WhatsApp uses for sender names in groups.
pub fn name_color(key: &str, dark: bool) -> Color32 {
    const DARK: [u32; 12] = [
        0x53bdeb, 0xfc9775, 0xa5b337, 0xd88deb, 0x06cf9c, 0xffbc38, 0xff72a1, 0x7f66ff, 0x25d366, 0xe26ab6, 0x42c7b8, 0xfa6533,
    ];
    const LIGHT: [u32; 12] = [
        0x1f7aec, 0xc4532d, 0x5e6b14, 0xa62c71, 0x027eb5, 0xb4876e, 0xd42a66, 0x5f66cd, 0x1fa855, 0xa52c71, 0x0c8fa1, 0xc83e0a,
    ];
    let h = key.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    let i = h as usize % 12;
    hex(if dark { DARK[i] } else { LIGHT[i] })
}

/// Avatar background for a chat without a picture.
pub fn avatar_color(key: &str) -> Color32 {
    if choice() == ThemeChoice::Mono {
        return hex(0x3f3f46);
    }
    const C: [u32; 10] = [0x6b7c85, 0x00a884, 0x53bdeb, 0xd88deb, 0xfc9775, 0x7f66ff, 0x42c7b8, 0xe26ab6, 0xa5b337, 0xffbc38];
    let h = key.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    hex(C[h as usize % C.len()])
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// The italic serif inside the BBM-style D/R status boxes (Georgia bold italic on Windows).
pub fn bbm_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bbm".into()))
}

fn fonts_dir() -> PathBuf {
    let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    win.join("Fonts")
}

fn read_first(names: &[&str]) -> Option<Vec<u8>> {
    let dir = fonts_dir();
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

/// Uses the fonts Windows already has (Segoe UI, Segoe Fluent Icons, Segoe UI Emoji) instead
/// of bundling any.
pub fn setup_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
    // double-clicks as fast or slow as set in Windows (egui's own limit is a hasty 0.3 s)
    let ms = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    ctx.options_mut(|o| o.input_options.max_double_click_delay = f64::from(ms) / 1000.0);
}

pub fn font_definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let regular = read_first(&["segoeui.ttf", "arial.ttf", "tahoma.ttf"]);
    let semibold = read_first(&["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]);
    let icons = read_first(&["SegoeIcons.ttf", "segmdl2.ttf"]);
    let emoji = read_first(&["seguiemj.ttf"]);
    let symbols = read_first(&["seguisym.ttf"]);
    // CJK, Thai, Devanagari… are not in Segoe UI; Arial Unicode-ish fallbacks
    let extra = read_first(&["Nirmala.ttc", "nirmala.ttf"]);

    let mut prop = vec![];
    let mut boldf = vec![];
    if let Some(b) = regular {
        fonts.font_data.insert("ui".into(), Arc::new(FontData::from_owned(b)));
        prop.push("ui".to_string());
    }
    if let Some(b) = semibold {
        fonts.font_data.insert("ui-bold".into(), Arc::new(FontData::from_owned(b)));
        boldf.push("ui-bold".to_string());
    } else {
        boldf.extend(prop.clone());
    }
    for (name, data) in [("icons", icons), ("emoji", emoji), ("symbols", symbols), ("extra", extra)] {
        if let Some(b) = data {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            prop.push(name.into());
            boldf.push(name.into());
        }
    }
    fonts.families.insert(FontFamily::Proportional, prop.clone());
    // `code` and ```blocks``` in messages
    let mut mono = vec![];
    if let Some(b) = read_first(&["consola.ttf", "cour.ttf"]) {
        // Consolas sits higher than Segoe UI on a shared line: lower it onto the same
        // baseline (measured by bidi::tests::mono_baseline, which prints the offset)
        let tweak = egui::epaint::text::FontTweak { y_offset_factor: 0.17, ..Default::default() };
        fonts.font_data.insert("mono".into(), Arc::new(FontData::from_owned(b).tweak(tweak)));
        mono.push("mono".to_string());
    }
    mono.extend(prop.iter().cloned());
    fonts.families.insert(FontFamily::Monospace, mono);
    fonts.families.insert(FontFamily::Name("bold".into()), boldf.clone());
    // Georgia bold italic: the closest Windows match for the BBM D/R lettering
    let mut bbm = vec![];
    if let Some(b) = read_first(&["georgiaz.ttf", "georgiai.ttf", "georgiab.ttf", "georgia.ttf"]) {
        fonts.font_data.insert("bbm-serif".into(), Arc::new(FontData::from_owned(b)));
        bbm.push("bbm-serif".to_string());
    }
    bbm.extend(boldf);
    fonts.families.insert(FontFamily::Name("bbm".into()), bbm);
    fonts
}

pub fn setup_style(ctx: &egui::Context) {
    for theme in [Theme::Light, Theme::Dark] {
        let p = pal(theme == Theme::Dark);
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Small, font(11.5)),
                (TextStyle::Body, font(14.5)),
                (TextStyle::Button, font(14.5)),
                (TextStyle::Heading, font(20.0)),
                (TextStyle::Monospace, font(13.0)),
            ]
            .into();
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(12.0, 6.0);
            s.spacing.interact_size.y = 30.0;
            s.spacing.scroll = egui::style::ScrollStyle::floating();
            let v = &mut s.visuals;
            v.panel_fill = p.panel;
            v.window_fill = p.window;
            v.extreme_bg_color = p.field;
            v.faint_bg_color = p.hover;
            v.hyperlink_color = p.tick_read;
            v.selection.bg_fill = p.selected;
            v.selection.stroke = Stroke::new(1.0, p.accent);
            v.text_cursor.stroke = Stroke::new(2.0, p.accent);
            v.window_corner_radius = CornerRadius::same(10);
            v.menu_corner_radius = CornerRadius::same(8);
            v.window_stroke = Stroke::new(1.0, p.line);
            v.popup_shadow = egui::epaint::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(60) };
            v.window_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 20, spread: 0, color: Color32::from_black_alpha(80) };
            v.override_text_color = None;
            for w in [
                &mut v.widgets.noninteractive,
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.corner_radius = CornerRadius::same(8);
            }
            v.widgets.noninteractive.fg_stroke.color = p.text;
            v.widgets.noninteractive.bg_stroke.color = p.line;
            v.widgets.inactive.fg_stroke.color = p.text;
            v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            v.widgets.inactive.bg_fill = p.hover;
            v.widgets.inactive.bg_stroke = Stroke::NONE;
            v.widgets.hovered.weak_bg_fill = p.hover;
            v.widgets.hovered.bg_fill = p.hover;
            v.widgets.hovered.bg_stroke = Stroke::NONE;
            v.widgets.hovered.fg_stroke.color = p.text;
            v.widgets.active.weak_bg_fill = p.selected;
            v.widgets.active.bg_fill = p.selected;
            v.widgets.active.fg_stroke.color = p.text;
            v.widgets.open.weak_bg_fill = p.hover;
            v.widgets.open.fg_stroke.color = p.text;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_choices_round_trip_and_default_original() {
        for c in ThemeChoice::ALL {
            assert_eq!(ThemeChoice::from_key(c.key()), c);
        }
        assert_eq!(ThemeChoice::from_key(""), ThemeChoice::Original);
        assert_eq!(ThemeChoice::from_key("nope"), ThemeChoice::Original);
        assert_eq!(ThemeChoice::ALL[0], ThemeChoice::Original);
        assert_eq!(ThemeChoice::Original.fixed_dark(), None);
        assert_eq!(ThemeChoice::Sand.fixed_dark(), Some(false));
        assert_eq!(ThemeChoice::Mono.fixed_dark(), Some(false));
    }

    #[test]
    fn named_palettes_are_readable() {
        // Text must contrast with panel and outgoing bubble in every theme.
        fn lum(c: Color32) -> f32 {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        }
        fn ratio(a: Color32, b: Color32) -> f32 {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        }
        for c in ThemeChoice::ALL {
            let p = match c {
                ThemeChoice::Original => original_pal(true),
                c => named_pal(c),
            };
            assert!(ratio(p.text, p.panel) > 4.5, "{c:?} text/panel");
            assert!(ratio(p.bubble_out_text, p.bubble_out) > 4.5, "{c:?} bubble");
            assert!(ratio(p.on_badge, p.badge) > 2.5, "{c:?} badge");
        }
        let light = original_pal(false);
        assert!(ratio(light.text, light.panel) > 4.5);
    }
}
