//! Ícone da bandeja com a CPU ao vivo: uma barra vertical que sobe com o uso. Puro: gera RGBA.

/// Lado do ícone em pixels (o Windows reduz ou amplia conforme o DPI).
pub const ICON_PX: u32 = 32;
/// Margem em volta da barra.
const MARGIN: usize = 4;
const FRAME: [u8; 4] = [0x6B, 0x72, 0x80, 0xFF];
const TRACK: [u8; 4] = [0x1F, 0x23, 0x2B, 0xFF];
const FILL: [u8; 4] = [0x4C, 0x9A, 0xFF, 0xFF];

/// RGBA `ICON_PX` × `ICON_PX`: moldura, trilha escura e preenchimento proporcional a `cpu` (0..=100).
pub fn cpu_icon_rgba(cpu: f32) -> Vec<u8> {
    let px = ICON_PX as usize;
    let inner = px - 2 * MARGIN;
    let filled = (cpu.clamp(0.0, 100.0) / 100.0 * inner as f32).round() as usize;
    let mut out = Vec::with_capacity(px * px * 4);
    for y in 0..px {
        for x in 0..px {
            let on_frame = (x == MARGIN - 1 || x == px - MARGIN)
                && (MARGIN - 1..=px - MARGIN).contains(&y)
                || (y == MARGIN - 1 || y == px - MARGIN) && (MARGIN - 1..=px - MARGIN).contains(&x);
            let inside = (MARGIN..px - MARGIN).contains(&x) && (MARGIN..px - MARGIN).contains(&y);
            let rgba = if on_frame {
                FRAME
            } else if inside && y >= px - MARGIN - filled {
                FILL
            } else if inside {
                TRACK
            } else {
                [0, 0, 0, 0]
            };
            out.extend_from_slice(&rgba);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * ICON_PX as usize + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn icon_has_one_rgba_pixel_per_position() {
        assert_eq!(cpu_icon_rgba(50.0).len(), (ICON_PX * ICON_PX * 4) as usize);
    }

    #[test]
    fn corners_stay_transparent() {
        let rgba = cpu_icon_rgba(100.0);
        assert_eq!(pixel(&rgba, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn fill_grows_with_cpu() {
        let px = ICON_PX as usize;
        let idle = cpu_icon_rgba(0.0);
        let busy = cpu_icon_rgba(100.0);
        let bottom = px - MARGIN - 1;
        assert_eq!(pixel(&idle, px / 2, bottom), TRACK);
        assert_eq!(pixel(&busy, px / 2, bottom), FILL);
        assert_eq!(pixel(&busy, px / 2, MARGIN), FILL);
    }
}
