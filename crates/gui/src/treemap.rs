//! Treemap "almofadado" do modo Espaço.
//!
//! Layout *squarified* (Bruls, Huizing e van Wijk): retângulos de área
//! proporcional ao tamanho, o mais quadrados possível. Relevo de *cushion
//! treemaps* (van Wijk e van de Wetering): cada nível soma uma parábola em x e
//! em y, e cada pixel é iluminado por uma luz oblíqua. As pastas ficam visíveis
//! como "almofadas" dentro de almofadas, sem bordas.

use buscaultra_core::space::{Category, SpaceNode};
use eframe::egui::{Color32, ColorImage, Pos2, Rect};

/// Altura da almofada do primeiro nível e fator a cada nível abaixo.
const H0: f32 = 0.5;
const FALLOFF: f32 = 0.75;
/// Luz ambiente e direcional (a luz vem de cima, à esquerda).
const AMBIENT: f32 = 0.38;
const DIFFUSE: f32 = 0.72;
const LIGHT: [f32; 3] = [-0.09759, -0.19518, 0.9759];
/// Abaixo disso (px) a pasta não é subdividida: vira um bloco só.
const MIN_SPLIT: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    /// Pasta (aberta, com filhos desenhados, ou fechada por falta de espaço/orçamento).
    Folder,
    /// "N itens menores" agrupados.
    Rest,
}

#[derive(Debug, Clone)]
pub struct Cell {
    pub rect: Rect,
    pub parent: Option<usize>,
    /// 0 = a pasta em foco.
    pub depth: u16,
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub cat: Category,
    pub kind: Kind,
    /// Desenhada como bloco (sem filhos visíveis).
    pub leaf: bool,
    /// Quantos itens o bloco "menores" agrupa.
    pub count: u64,
    surface: [f32; 4],
}

#[derive(Default)]
pub struct Map {
    pub cells: Vec<Cell>,
}

/// Retângulos de área proporcional a `sizes` (ordem decrescente) dentro de `rect`.
pub fn squarify(sizes: &[f64], rect: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 || rect.area() <= 0.0 {
        return vec![Rect::from_min_size(rect.min, eframe::egui::Vec2::ZERO); sizes.len()];
    }
    let scale = f64::from(rect.area()) / total;
    let areas: Vec<f64> = sizes.iter().map(|s| s * scale).collect();
    let mut free = rect;
    let mut i = 0;
    while i < areas.len() {
        let side = f64::from(free.width().min(free.height())).max(1e-6);
        let worst = |sum: f64, min: f64, max: f64| (side * side * max / (sum * sum)).max(sum * sum / (side * side * min));
        let (mut end, mut sum) = (i + 1, areas[i]);
        let (mut min, mut max) = (areas[i], areas[i]);
        while end < areas.len() {
            let a = areas[end];
            let (nsum, nmin, nmax) = (sum + a, min.min(a), max.max(a));
            if a <= 0.0 || worst(nsum, nmin, nmax) > worst(sum, min, max) {
                break;
            }
            (sum, min, max) = (nsum, nmin, nmax);
            end += 1;
        }
        // A fileira ocupa uma faixa ao longo do lado menor.
        let horizontal = free.width() >= free.height();
        let thick = if horizontal { sum / f64::from(free.height().max(1e-6)) } else { sum / f64::from(free.width().max(1e-6)) } as f32;
        let mut pos = if horizontal { free.min.y } else { free.min.x };
        for &a in &areas[i..end] {
            let len = if sum > 0.0 { (a / sum) as f32 * if horizontal { free.height() } else { free.width() } } else { 0.0 };
            out.push(if horizontal {
                Rect::from_min_max(Pos2::new(free.min.x, pos), Pos2::new(free.min.x + thick, pos + len))
            } else {
                Rect::from_min_max(Pos2::new(pos, free.min.y), Pos2::new(pos + len, free.min.y + thick))
            });
            pos += len;
        }
        free = if horizontal {
            Rect::from_min_max(Pos2::new((free.min.x + thick).min(free.max.x), free.min.y), free.max)
        } else {
            Rect::from_min_max(Pos2::new(free.min.x, (free.min.y + thick).min(free.max.y)), free.max)
        };
        i = end;
    }
    out
}

/// Soma a parábola de um nível ao relevo (`s` = [x1, x2, y1, y2]).
fn ridge(mut s: [f32; 4], r: Rect, h: f32) -> [f32; 4] {
    let (w, hh) = (r.width().max(1e-3), r.height().max(1e-3));
    s[0] += 4.0 * h * (r.max.x + r.min.x) / w;
    s[1] -= 4.0 * h / w;
    s[2] += 4.0 * h * (r.max.y + r.min.y) / hh;
    s[3] -= 4.0 * h / hh;
    s
}

impl Map {
    /// Distribui a árvore num retângulo de `w` x `h` pixels.
    pub fn layout(root: &SpaceNode, w: f32, h: f32) -> Self {
        let mut map = Map::default();
        let rect = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(w, h));
        map.place(root, rect, None, 0, H0, [0.0; 4]);
        map
    }

    fn place(&mut self, node: &SpaceNode, rect: Rect, parent: Option<usize>, depth: u16, h: f32, surface: [f32; 4]) {
        let surface = ridge(surface, rect, h);
        let id = self.cells.len();
        let split = node.dir && rect.width() >= MIN_SPLIT && rect.height() >= MIN_SPLIT;
        let kids: Vec<&SpaceNode> = node.children.iter().filter(|c| c.size > 0).collect();
        // Blocos agrupados: "N itens menores" e "N itens excluídos da busca".
        let groups: Vec<(buscaultra_core::space::Rest, &str)> = [(node.rest, "itens menores"), (node.hidden, "itens excluídos da busca")]
            .into_iter()
            .filter_map(|(r, label)| r.filter(|r| r.size > 0).map(|r| (r, label)))
            .collect();
        let leaf = !split || (kids.is_empty() && groups.is_empty());
        self.cells.push(Cell {
            rect,
            parent,
            depth,
            name: node.name.clone(),
            size: node.size,
            files: node.files,
            cat: node.cat,
            kind: if node.dir { Kind::Folder } else { Kind::File },
            leaf,
            count: 0,
            surface,
        });
        if leaf {
            return;
        }
        let mut sizes: Vec<f64> = kids.iter().map(|c| c.size as f64).collect();
        sizes.extend(groups.iter().map(|(r, _)| r.size as f64));
        // Ordem decrescente para o squarified (o "menores" pode ser maior que um filho).
        let mut order: Vec<usize> = (0..sizes.len()).collect();
        order.sort_by(|a, b| sizes[*b].total_cmp(&sizes[*a]));
        let sorted: Vec<f64> = order.iter().map(|&k| sizes[k]).collect();
        let rects = squarify(&sorted, rect);
        for (&k, r) in order.iter().zip(rects) {
            match kids.get(k) {
                Some(child) => self.place(child, r, Some(id), depth + 1, h * FALLOFF, surface),
                None => {
                    let (rest, label) = groups[k - kids.len()];
                    self.cells.push(Cell {
                        rect: r,
                        parent: Some(id),
                        depth: depth + 1,
                        name: format!("{} {label}", rest.count),
                        size: rest.size,
                        files: 0,
                        cat: Category::Other,
                        kind: Kind::Rest,
                        leaf: true,
                        count: rest.count,
                        surface: ridge(surface, r, h * FALLOFF),
                    });
                }
            }
        }
    }

    /// Bloco sob o ponto (em pixels do mapa).
    pub fn leaf_at(&self, p: Pos2) -> Option<usize> {
        self.cells.iter().rposition(|c| c.leaf && c.rect.contains(p))
    }

    /// Nomes do primeiro nível abaixo da raiz até `i` (para montar o caminho).
    pub fn chain(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        let mut cur = i;
        while let Some(p) = self.cells[cur].parent {
            out.push(p);
            cur = p;
        }
        out.reverse();
        out
    }

    /// Caminho completo de `i`, a partir do caminho da raiz do mapa.
    pub fn path(&self, base: &str, i: usize) -> String {
        let mut path = base.trim_end_matches('\\').to_owned();
        for &c in self.chain(i).iter().skip(1) {
            path.push('\\');
            path.push_str(&self.cells[c].name);
        }
        path
    }

    /// Imagem com o relevo: cada bloco iluminado por pixel na cor da sua categoria.
    pub fn render(&self, w: usize, h: usize, background: Color32, color: impl Fn(&Cell) -> Color32) -> ColorImage {
        let mut img = ColorImage::filled([w, h], background);
        for c in self.cells.iter().filter(|c| c.leaf) {
            let base = color(c);
            let [r, g, b, _] = base.to_array();
            let (x0, x1) = (c.rect.min.x.round().max(0.0) as usize, (c.rect.max.x.round() as usize).min(w));
            let (y0, y1) = (c.rect.min.y.round().max(0.0) as usize, (c.rect.max.y.round() as usize).min(h));
            let s = c.surface;
            for y in y0..y1 {
                let ny = -(2.0 * s[3] * (y as f32 + 0.5) + s[2]);
                let row = &mut img.pixels_mut()[y * w..y * w + w];
                for (x, px) in row.iter_mut().enumerate().take(x1).skip(x0) {
                    let nx = -(2.0 * s[1] * (x as f32 + 0.5) + s[0]);
                    let cos = (nx * LIGHT[0] + ny * LIGHT[1] + LIGHT[2]) / (nx * nx + ny * ny + 1.0).sqrt();
                    let k = AMBIENT + DIFFUSE * cos.max(0.0);
                    let ch = |v: u8| (f32::from(v) * k).min(255.0) as u8;
                    *px = Color32::from_rgb(ch(r), ch(g), ch(b));
                }
            }
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_core::space::Rest;

    fn node(name: &str, size: u64, dir: bool, children: Vec<SpaceNode>) -> SpaceNode {
        SpaceNode { name: name.into(), size, files: 1, dir, cat: if dir { Category::Folder } else { Category::Video }, children, rest: None, hidden: None }
    }

    #[test]
    fn squarified_areas_are_proportional_and_disjoint() {
        let rect = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(600.0, 400.0));
        let sizes = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let rects = squarify(&sizes, rect);
        let total: f64 = sizes.iter().sum();
        for (s, r) in sizes.iter().zip(&rects) {
            let expected = s / total * 240_000.0;
            assert!((f64::from(r.area()) - expected).abs() < 1.0, "{s}: {} != {expected}", r.area());
            assert!(rect.expand(0.01).contains_rect(*r));
            assert!(r.width().max(r.height()) / r.width().min(r.height()) < 4.0, "proporção ruim: {r:?}");
        }
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(a.intersect(*b).area() < 0.01, "sobreposição {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn layout_nests_and_paths_rebuild() {
        let mut root = node("C:", 100, true, vec![node("a", 60, true, vec![node("f.mp4", 60, false, vec![])]), node("b.mp4", 30, false, vec![])]);
        root.rest = Some(Rest { size: 10, count: 7 });
        let map = Map::layout(&root, 200.0, 100.0);
        assert_eq!(map.cells.len(), 5);
        let f = map.cells.iter().position(|c| c.name == "f.mp4").unwrap();
        assert_eq!(map.path(r"C:\", f), r"C:\a\f.mp4");
        let rest = map.cells.iter().find(|c| c.kind == Kind::Rest).unwrap();
        assert_eq!((rest.count, rest.name.as_str()), (7, "7 itens menores"));
        let center = map.cells[f].rect.center();
        assert_eq!(map.leaf_at(center), Some(f));
        let leaf_area: f32 = map.cells.iter().filter(|c| c.leaf).map(|c| c.rect.area()).sum();
        assert!((leaf_area - 20_000.0).abs() < 1.0);
    }

    #[test]
    fn cushion_is_brighter_in_the_middle_than_at_the_edges() {
        let root = node("x.mp4", 1, false, vec![]);
        let map = Map::layout(&root, 100.0, 100.0);
        let img = map.render(100, 100, Color32::BLACK, |_| Color32::from_rgb(200, 200, 200));
        let at = |x: usize, y: usize| img.pixels()[y * 100 + x].r();
        assert!(at(45, 45) > at(99, 99), "centro {} borda {}", at(45, 45), at(99, 99));
        assert!(at(2, 2) > at(97, 97), "luz vem de cima à esquerda");
    }
}
