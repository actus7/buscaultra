//! Visual: superfícies neutras no estilo do macOS/iOS, cor de destaque do
//! Windows, fontes nativas (Segoe UI Variable, Cascadia Mono só para código,
//! Segoe Fluent Icons para ícones).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke};

use crate::prefs::Theme;

/// Família com os glifos de Segoe Fluent Icons (ver [`icon`]).
pub const ICONS: &str = "icons";
/// Segoe UI Semibold, para títulos e cabeçalhos.
pub const SEMIBOLD: &str = "semibold";

pub const UI_SIZE: f32 = 13.0;

/// Espaçamento em grade de 4 px.
pub mod space {
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
}

/// Raios de canto.
pub mod radius {
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 10.0;
    pub const PILL: f32 = 999.0;
}

/// Altura dos controles.
pub mod control {
    pub const COMPACT: f32 = 28.0;
    pub const STD: f32 = 32.0;
}

/// Papéis tipográficos: cada texto da interface usa um destes.
#[derive(Clone, Copy)]
pub enum TextRole {
    Title,
    Body,
    Metric,
    Label,
}

pub fn text_font(role: TextRole) -> FontId {
    match role {
        TextRole::Title => semibold(15.0),
        TextRole::Body => FontId::proportional(13.0),
        TextRole::Metric => semibold(20.0),
        TextRole::Label => FontId::proportional(11.0),
    }
}

/// Tom de estado, usado por pílulas e cartões de métrica.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Danger,
}

pub fn tone_color(p: &Palette, tone: Tone) -> Color32 {
    match tone {
        Tone::Neutral => p.text2,
        Tone::Accent => p.accent,
        Tone::Success => p.ok,
        Tone::Danger => p.danger,
    }
}

/// Glifos de Segoe Fluent Icons usados na interface.
pub mod icon {
    pub const SEARCH: &str = "\u{E721}";
    pub const CLEAR: &str = "\u{E894}";
    pub const HELP: &str = "\u{E897}";
    pub const STAR: &str = "\u{E734}";
    pub const PREVIEW: &str = "\u{E8A1}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DOC: &str = "\u{E8A5}";
    pub const BOLT: &str = "\u{E945}";
    pub const PC: &str = "\u{EC4E}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const CHEVRON: &str = "\u{E70D}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
    pub const BACK: &str = "\u{E72B}";
    pub const PIN: &str = "\u{E718}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const WARN: &str = "\u{E7BA}";
    pub const MORE: &str = "\u{E712}";
    pub const OPTIONS: &str = "\u{E9E9}";
    pub const CHECK: &str = "\u{E73E}";
    pub const ERROR: &str = "\u{E783}";
    pub const COPY: &str = "\u{E8C8}";
    pub const LOCK: &str = "\u{E72E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const INFO: &str = "\u{E946}";
    pub const SETTINGS: &str = "\u{E713}";
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub bg2: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    pub surface3: Color32,
    pub line: Color32,
    pub text: Color32,
    pub text2: Color32,
    /// Texto secundário com contraste WCAG AA (~5:1).
    pub text3: Color32,
    pub hover: Color32,
    /// Linhas alternadas da lista.
    pub stripe: Color32,
    pub sel: Color32,
    pub sel_line: Color32,
    pub mark_bg: Color32,
    pub mark_fg: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub accent: Color32,
    /// Fundo tingido do destaque (itens ativos).
    pub accent_soft: Color32,
    /// Borda dos itens ativos.
    pub accent_line: Color32,
    /// Texto sobre fundo `accent` (botão principal).
    pub on_accent: Color32,
    /// Texto sobre fundo `danger` (botão perigo): tem contraste AA em qualquer tema.
    pub on_danger: Color32,
    /// Trilho do interruptor desligado.
    pub switch_off: Color32,
    /// Bolinha do interruptor.
    pub knob: Color32,
    /// Opção escolhida do controle segmentado.
    pub segment_knob: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, (a * 255.0) as u8)
}

/// Derivadas do destaque: calculadas em [`with_accent`].
const DERIVED: Color32 = Color32::TRANSPARENT;

const DARK: Palette = Palette {
    bg: rgb(0x161618),
    bg2: rgb(0x1b1b1e),
    surface: rgb(0x1e1e21),
    surface2: rgb(0x27272b),
    surface3: rgb(0x313136),
    line: rgb(0x2e2e33),
    text: rgb(0xf2f2f5),
    text2: rgb(0xababb3),
    text3: rgb(0x8e8e96),
    hover: rgba(255, 255, 255, 0.05),
    stripe: rgba(255, 255, 255, 0.022),
    sel: DERIVED,
    sel_line: DERIVED,
    mark_bg: rgba(255, 214, 10, 0.22),
    mark_fg: rgb(0xffd60a),
    danger: rgb(0xff6961),
    ok: rgb(0x30d158),
    warn: rgb(0xffb340),
    accent: rgb(0x8b7cff),
    accent_soft: DERIVED,
    accent_line: DERIVED,
    on_accent: DERIVED,
    on_danger: rgb(0x111114),
    switch_off: rgb(0x313136),
    knob: Color32::WHITE,
    segment_knob: rgb(0x48484f),
};

const LIGHT: Palette = Palette {
    bg: rgb(0xf5f5f7),
    bg2: rgb(0xeeeef1),
    surface: rgb(0xffffff),
    surface2: rgb(0xf5f5f7),
    surface3: rgb(0xe8e8ed),
    line: rgb(0xe2e2e7),
    text: rgb(0x1d1d1f),
    text2: rgb(0x55555c),
    text3: rgb(0x636369),
    hover: rgba(0, 0, 0, 0.04),
    stripe: rgba(0, 0, 0, 0.022),
    sel: DERIVED,
    sel_line: DERIVED,
    mark_bg: rgba(255, 204, 0, 0.35),
    mark_fg: rgb(0x6b4f00),
    danger: rgb(0xb00010),
    ok: rgb(0x248a3d),
    warn: rgb(0xb25000),
    accent: rgb(0x5b49f0),
    accent_soft: DERIVED,
    accent_line: DERIVED,
    on_accent: DERIVED,
    on_danger: Color32::WHITE,
    switch_off: rgb(0xe3e3e8),
    knob: Color32::WHITE,
    segment_knob: Color32::WHITE,
};

// ------------------------------------------------------------ destaque do Windows

const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
/// Bit que marca o slot como preenchido (o RGB fica nos 24 bits de baixo).
const ACCENT_SET: u32 = 1 << 24;
/// [tema escuro, tema claro]; 0 = usar o violeta padrão.
static ACCENT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// `AccentPalette`: 8 cores RGBA, das mais claras às mais escuras. O Windows usa
/// a Light2 (índice 1) no tema escuro e a Dark1 (índice 4) no claro.
fn decode_accent(bytes: &[u8]) -> Option<[Color32; 2]> {
    let at = |i: usize| bytes.get(i * 4..i * 4 + 3).map(|c| Color32::from_rgb(c[0], c[1], c[2]));
    Some([at(1)?, at(4)?])
}

/// Lê a cor de destaque do Windows (no início e quando a janela volta ao foco).
pub fn load_accent() {
    let colors = windows_registry::CURRENT_USER
        .open(ACCENT_KEY)
        .and_then(|k| k.get_value("AccentPalette"))
        .ok()
        .and_then(|v| decode_accent(&v));
    for (i, slot) in ACCENT.iter().enumerate() {
        let packed = colors.map_or(0, |c| ACCENT_SET | u32::from_be_bytes([0, c[i].r(), c[i].g(), c[i].b()]));
        slot.store(packed, Ordering::Relaxed);
    }
}

fn accent(dark: bool) -> Option<Color32> {
    let v = ACCENT[usize::from(!dark)].load(Ordering::Relaxed);
    (v & ACCENT_SET != 0).then(|| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn luminance(c: Color32) -> f32 {
    (0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())) / 255.0
}

fn with_accent(mut p: Palette, dark: bool) -> Palette {
    if let Some(c) = accent(dark) {
        p.accent = c;
    }
    let c = p.accent;
    let tint = |a: f32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8);
    p.accent_soft = tint(if dark { 0.16 } else { 0.10 });
    p.accent_line = tint(0.45);
    p.sel = tint(if dark { 0.26 } else { 0.16 });
    p.sel_line = tint(0.6);
    p.on_accent = if luminance(c) > 0.55 { rgb(0x111114) } else { Color32::WHITE };
    p
}

pub(crate) fn palette_for(dark: bool) -> Palette {
    with_accent(if dark { DARK } else { LIGHT }, dark)
}

pub fn palette(ctx: &egui::Context) -> Palette {
    palette_for(ctx.global_style().visuals.dark_mode)
}

// ------------------------------------------------------------ fontes

/// Números da lista e da barra de status (Segoe tem algarismos de largura fixa).
pub fn data_font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Código, sintaxe de busca e prévia de texto.
pub fn code_font(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

fn system_font(file: &str) -> Option<Arc<FontData>> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    std::fs::read(dir.join("Fonts").join(file)).ok().map(|b| Arc::new(FontData::from_owned(b)))
}

/// Carrega as fontes do sistema na frente das embutidas do egui (que ficam de reserva).
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, files: &[&str], families: &[FontFamily]| {
        let Some(data) = files.iter().find_map(|f| system_font(f)) else { return };
        fonts.font_data.insert(name.into(), data);
        for family in families {
            fonts.families.entry(family.clone()).or_default().insert(0, name.into());
        }
    };
    let icons = FontFamily::Name(ICONS.into());
    let semibold = FontFamily::Name(SEMIBOLD.into());
    // Ordem inversa: cada inserção vai para a frente da lista.
    add("symbols", &["seguisym.ttf"], &[FontFamily::Proportional, semibold.clone()]);
    // Também na proporcional, para ícones misturados com texto (ex.: "Conteúdo").
    add("fluent", &["SegoeIcons.ttf", "segmdl2.ttf"], &[icons.clone(), FontFamily::Proportional]);
    add("mono", &["CascadiaMono.ttf", "consola.ttf"], &[FontFamily::Monospace]);
    add("semibold", &["seguisb.ttf", "segoeuib.ttf"], std::slice::from_ref(&semibold));
    // Segoe UI Variable (Windows 11) é a fonte do sistema; Segoe UI no 10.
    add("ui", &["SegUIVar.ttf", "segoeui.ttf"], &[FontFamily::Proportional]);
    // Famílias nomeadas precisam existir mesmo sem a fonte do sistema.
    for family in [icons, semibold] {
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        fonts.families.entry(family).or_default().extend(fallback);
    }
    ctx.set_fonts(fonts);
}

// ------------------------------------------------------------ estilo

const DISABLED_ALPHA: f32 = 0.65;

fn visuals(p: &Palette, dark: bool) -> egui::Visuals {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let radius = CornerRadius::same(8);
    v.panel_fill = p.bg;
    // Desabilitado continua legível (as abas do índice sem administrador).
    v.disabled_alpha = DISABLED_ALPHA;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.surface; // caixas de texto
    v.faint_bg_color = p.bg2;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);
    let shadow_alpha = if dark { 110 } else { 34 };
    v.popup_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(shadow_alpha) };
    v.window_shadow = Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(shadow_alpha) };
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.sel_line;
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.text_cursor.stroke = Stroke::new(1.5, p.accent);
    let w = &mut v.widgets;
    for (state, fill, stroke) in [
        (&mut w.noninteractive, p.bg, p.line),
        (&mut w.inactive, p.surface2, Color32::TRANSPARENT),
        (&mut w.hovered, p.surface3, Color32::TRANSPARENT),
        (&mut w.active, p.surface3, p.accent_line),
        (&mut w.open, p.surface3, Color32::TRANSPARENT),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.corner_radius = radius;
        state.fg_stroke.color = p.text;
        state.expansion = 0.0;
    }
    w.noninteractive.fg_stroke.color = p.text2;
    w.inactive.fg_stroke.color = p.text2;
    v
}

/// Aplica as cores dos dois temas e a preferência (sistema/escuro/claro).
pub fn apply(ctx: &egui::Context, theme: Theme) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&palette_for(true), true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(&palette_for(false), false));
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
    });
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(UI_SIZE));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(UI_SIZE));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Monospace, code_font(12.5));
        s.text_styles.insert(egui::TextStyle::Heading, semibold(18.0));
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.interaction.selectable_labels = false;
        s.animation_time = 0.12;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_palette_picks_light2_for_dark_and_dark1_for_light() {
        let mut bytes = [0u8; 32];
        bytes[4..7].copy_from_slice(&[1, 2, 3]);
        bytes[16..19].copy_from_slice(&[4, 5, 6]);
        assert_eq!(decode_accent(&bytes), Some([Color32::from_rgb(1, 2, 3), Color32::from_rgb(4, 5, 6)]));
        assert_eq!(decode_accent(&bytes[..12]), None);
    }

    /// Razão de contraste WCAG entre duas cores.
    fn contrast(a: Color32, b: Color32) -> f32 {
        fn linear(v: u8) -> f32 {
            let s = f32::from(v) / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        }
        let lum = |c: Color32| 0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b());
        let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn danger_button_text_meets_wcag_aa_in_both_themes() {
        assert!(contrast(DARK.on_danger, DARK.danger) >= 4.5);
        assert!(contrast(LIGHT.on_danger, LIGHT.danger) >= 4.5);
    }

    #[test]
    fn secondary_text_meets_wcag_aa_on_main_surfaces() {
        for p in [DARK, LIGHT] {
            for bg in [p.bg, p.bg2, p.surface] {
                assert!(contrast(p.text2, bg) >= 4.5, "text2 sobre {bg:?}");
                assert!(contrast(p.text3, bg) >= 4.5, "text3 sobre {bg:?}");
            }
        }
    }

    #[test]
    fn text_on_accent_keeps_contrast() {
        let light = with_accent(Palette { accent: rgb(0x99ebff), ..DARK }, true);
        let dark = with_accent(Palette { accent: rgb(0x003e92), ..LIGHT }, false);
        // Sem destaque do Windows carregado, os testes usam a cor passada.
        if accent(true).is_none() {
            assert_ne!(light.on_accent, Color32::WHITE);
        }
        if accent(false).is_none() {
            assert_eq!(dark.on_accent, Color32::WHITE);
        }
    }
}
