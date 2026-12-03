//! Visual: paleta grafite/papel com acento violeta, fontes nativas do Windows
//! (Segoe UI, Cascadia Mono para dados, Segoe Fluent Icons para ícones).

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};

use crate::prefs::Theme;

/// Família com os glifos de Segoe Fluent Icons (ver [`icon`]).
pub const ICONS: &str = "icons";
/// Segoe UI Semibold, para títulos e cabeçalhos.
pub const SEMIBOLD: &str = "semibold";

pub const UI_SIZE: f32 = 13.0;

/// Glifos de Segoe Fluent Icons usados na interface.
pub mod icon {
    pub const SEARCH: &str = "\u{E721}";
    pub const CLEAR: &str = "\u{E894}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const HELP: &str = "\u{E897}";
    pub const STAR: &str = "\u{E734}";
    pub const EXPORT: &str = "\u{EDE1}";
    pub const PREVIEW: &str = "\u{E8A1}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DOC: &str = "\u{E8A5}";
    pub const BOLT: &str = "\u{E945}";
    pub const PC: &str = "\u{EC4E}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const CHEVRON: &str = "\u{E70D}";
    pub const PIN: &str = "\u{E718}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const WARN: &str = "\u{E7BA}";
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
    /// Texto secundário com contraste WCAG AA (~5,2:1).
    pub text3: Color32,
    pub hover: Color32,
    pub sel: Color32,
    pub sel_line: Color32,
    pub mark_bg: Color32,
    pub mark_fg: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    /// Fundo tingido do destaque (itens ativos).
    pub accent_soft: Color32,
    /// Borda dos itens ativos.
    pub accent_line: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, (a * 255.0) as u8)
}

pub const DARK: Palette = Palette {
    bg: rgb(0x121216),
    bg2: rgb(0x17171c),
    surface: rgb(0x1d1d23),
    surface2: rgb(0x24242c),
    surface3: rgb(0x2d2d37),
    line: rgb(0x2c2c35),
    text: rgb(0xececf1),
    text2: rgb(0xa7a7b4),
    text3: rgb(0x8a8a98),
    hover: rgba(255, 255, 255, 0.045),
    sel: rgba(123, 108, 255, 0.2),
    sel_line: rgba(123, 108, 255, 0.55),
    mark_bg: rgba(31, 182, 255, 0.18),
    mark_fg: rgb(0x8fdcff),
    danger: rgb(0xff6b7a),
    ok: rgb(0x3ddc97),
    warn: rgb(0xffc857),
    accent: rgb(0x7b6cff),
    accent2: rgb(0x1fb6ff),
    accent_soft: rgba(123, 108, 255, 0.14),
    accent_line: rgba(123, 108, 255, 0.45),
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xf3f3f6),
    bg2: rgb(0xececf1),
    surface: rgb(0xffffff),
    surface2: rgb(0xf6f6f9),
    surface3: rgb(0xebebf1),
    line: rgb(0xe1e1e8),
    text: rgb(0x17171c),
    text2: rgb(0x565663),
    text3: rgb(0x6b6b78),
    hover: rgba(20, 20, 40, 0.04),
    sel: rgba(109, 91, 255, 0.13),
    sel_line: rgba(109, 91, 255, 0.5),
    mark_bg: rgba(31, 182, 255, 0.22),
    mark_fg: rgb(0x005b8f),
    danger: rgb(0xd92d43),
    ok: rgb(0x16a36a),
    warn: rgb(0xb77900),
    accent: rgb(0x5b49f0),
    accent2: rgb(0x1fb6ff),
    accent_soft: rgba(109, 91, 255, 0.1),
    accent_line: rgba(109, 91, 255, 0.4),
};

pub fn palette(ctx: &egui::Context) -> &'static Palette {
    if ctx.global_style().visuals.dark_mode { &DARK } else { &LIGHT }
}

pub fn data_font(size: f32) -> FontId {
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
    add("ui", &["segoeui.ttf"], &[FontFamily::Proportional]);
    // Famílias nomeadas precisam existir mesmo sem a fonte do sistema.
    for family in [icons, semibold] {
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        fonts.families.entry(family).or_default().extend(fallback);
    }
    ctx.set_fonts(fonts);
}

fn visuals(p: &Palette, dark: bool) -> egui::Visuals {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let radius = CornerRadius::same(6);
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.surface; // caixas de texto
    v.faint_bg_color = p.bg2;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent2;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.sel_line;
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.text_cursor.stroke = Stroke::new(1.5, p.accent);
    let w = &mut v.widgets;
    for (state, fill, stroke) in [
        (&mut w.noninteractive, p.bg, p.line),
        (&mut w.inactive, p.surface2, p.line),
        (&mut w.hovered, p.surface3, p.line),
        (&mut w.active, p.surface3, p.accent),
        (&mut w.open, p.surface3, p.line),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.corner_radius = radius;
        state.fg_stroke.color = p.text;
    }
    w.noninteractive.fg_stroke.color = p.text2;
    w.inactive.fg_stroke.color = p.text2;
    v
}

/// Aplica as cores dos dois temas e a preferência (sistema/escuro/claro).
pub fn apply(ctx: &egui::Context, theme: Theme) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&DARK, true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(&LIGHT, false));
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
    });
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(UI_SIZE));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(UI_SIZE));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.5));
        s.text_styles.insert(egui::TextStyle::Monospace, data_font(12.5));
        s.text_styles.insert(egui::TextStyle::Heading, semibold(18.0));
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.item_spacing = egui::vec2(6.0, 6.0);
        s.interaction.selectable_labels = false;
    });
}
