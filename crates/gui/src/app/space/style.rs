//! Cores e percentuais do modo Espaço. Funções puras, testadas sem tela.

use buscaultra_core::space::Category;
use eframe::egui::Color32;

use crate::treemap::{Cell, Kind};

/// Limiar de luminância relativa (WCAG) em que texto preto e branco têm o mesmo contraste.
const INK_SWITCH: f32 = 0.179;
const INK_DARK: u8 = 20;

pub fn category_color(cat: Category, dark: bool) -> Color32 {
    let hex = match cat {
        Category::Video => 0x8b5cf6,
        Category::Image => 0x22c55e,
        Category::Audio => 0xec4899,
        Category::Document => 0x3b82f6,
        Category::Code => 0x06b6d4,
        Category::Archive => 0xf59e0b,
        Category::Program => 0x6366f1,
        Category::System => 0x64748b,
        Category::Other => 0xa3a3a3,
        Category::Folder => 0x94a3b8,
    };
    let c = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    if dark {
        c
    } else {
        c.gamma_multiply(0.92)
    }
}

fn rest_color(dark: bool) -> Color32 {
    if dark {
        Color32::from_gray(90)
    } else {
        Color32::from_gray(170)
    }
}

/// Cor de um bloco do mapa: pasta agrupada, "menores" ou a categoria do arquivo.
pub fn cell_fill(cell: &Cell, dark: bool) -> Color32 {
    if cell.kind == Kind::Rest {
        rest_color(dark)
    } else {
        category_color(cell.cat, dark)
    }
}

/// Texto preto ou branco, o que tiver mais contraste sobre `fill`.
pub fn ink_for(fill: Color32) -> Color32 {
    if relative_luminance(fill) > INK_SWITCH {
        Color32::from_gray(INK_DARK)
    } else {
        Color32::WHITE
    }
}

fn relative_luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_array();
    let lin = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// Percentual de `part` sobre `total`: "33%", "0,5%" ou "—" sem total.
pub fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return "—".into();
    }
    let p = part as f64 * 100.0 / total as f64;
    if p >= 10.0 {
        format!("{p:.0}%")
    } else {
        format!("{p:.1}%").replace('.', ",")
    }
}

/// Caminho de um filho: `C:\` + `Users` → `C:\Users`.
pub fn child_path(base: &str, name: &str) -> String {
    format!("{}\\{name}", base.trim_end_matches('\\'))
}

/// Nó sem filhos nem agrupamentos, para os testes destes módulos.
#[cfg(test)]
use buscaultra_core::space::SpaceNode;

#[cfg(test)]
pub fn leaf_node(name: &str, size: u64, dir: bool) -> SpaceNode {
    SpaceNode {
        name: name.into(),
        size,
        files: 1,
        dir,
        cat: if dir {
            Category::Folder
        } else {
            Category::Video
        },
        children: Vec::new(),
        rest: None,
        hidden: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_uses_one_decimal_below_ten() {
        assert_eq!(percent(1, 3), "33%");
        assert_eq!(percent(1, 200), "0,5%");
        assert_eq!(percent(1, 0), "—");
    }

    #[test]
    fn ink_is_dark_on_light_fills_and_white_on_dark_ones() {
        assert_eq!(ink_for(Color32::BLACK), Color32::WHITE);
        assert_eq!(ink_for(Color32::WHITE), Color32::from_gray(INK_DARK));
        // Cinza claro da categoria "Outros" pede texto escuro, não branco.
        assert_eq!(
            ink_for(Color32::from_rgb(0xa3, 0xa3, 0xa3)),
            Color32::from_gray(INK_DARK)
        );
        assert_eq!(ink_for(Color32::from_rgb(0x1e, 0x29, 0x3b)), Color32::WHITE);
    }

    #[test]
    fn child_path_does_not_double_the_separator() {
        assert_eq!(child_path(r"C:\", "Users"), r"C:\Users");
        assert_eq!(child_path(r"C:\Users", "ana"), r"C:\Users\ana");
    }
}
