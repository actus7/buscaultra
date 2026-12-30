//! Uso de espaço por pasta (modo "Espaço" da interface).
//!
//! O índice só guarda o pai de cada entrada. [`Sizes::build`] soma os tamanhos
//! de baixo para cima em O(n) e monta a lista de filhos de cada pasta (CSR,
//! ordenada do maior para o menor). [`Sizes::tree`] devolve só os maiores itens
//! a partir de uma pasta, dentro de um orçamento de nós: o treemap mostra
//! milhares de retângulos sem trafegar o volume inteiro.

use std::collections::{BinaryHeap, HashMap};

use rayon::prelude::*;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::index::{Volume, NO_PARENT};

/// Profundidade de quem não alcança a raiz (órfão ou ciclo).
const UNREACHABLE: u32 = u32::MAX;
const MAX_DEPTH: u32 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Video,
    Image,
    Audio,
    Document,
    Code,
    Archive,
    Program,
    System,
    Other,
    Folder,
}

impl Category {
    pub const FILES: [Category; 9] = [
        Category::Video,
        Category::Image,
        Category::Audio,
        Category::Document,
        Category::Code,
        Category::Archive,
        Category::Program,
        Category::System,
        Category::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Video => "Vídeos",
            Category::Image => "Imagens",
            Category::Audio => "Áudio",
            Category::Document => "Documentos",
            Category::Code => "Código",
            Category::Archive => "Compactados",
            Category::Program => "Programas",
            Category::System => "Sistema",
            Category::Other => "Outros",
            Category::Folder => "Pastas",
        }
    }
}

const CODE: &str = "c;cc;cpp;cxx;h;hh;hpp;hxx;cs;csproj;sln;fs;go;java;kt;kts;scala;groovy;gradle;js;mjs;cjs;jsx;ts;mts;cts;tsx;vue;svelte;py;pyi;ipynb;rb;rs;php;lua;swift;m;mm;dart;r;pl;sh;bash;ps1;psm1;bat;cmd;sql;css;scss;sass;less;html;htm;json;jsonc;toml;yaml;yml;xml;xaml;md;lock;map;wasm";
const PROGRAM: &str = "exe;dll;sys;drv;ocx;msi;msp;msu;msix;msixbundle;appx;appxbundle;cab;lib;a;so;dylib;obj;o;pdb;ilk;exp;pch;rlib;rmeta;node;pyd;pyc;class;jar;nupkg;vsix";
const SYSTEM_FILES: &[&str] = &["pagefile.sys", "hiberfil.sys", "swapfile.sys", "memory.dmp"];
/// Discos de máquinas virtuais e imagens do sistema.
const SYSTEM_EXT: &str = "vhd;vhdx;vmdk;vdi;qcow2;avhdx;wim;esd;swp;dmp";

fn by_ext() -> &'static HashMap<&'static str, Category> {
    static MAP: OnceLock<HashMap<&'static str, Category>> = OnceLock::new();
    MAP.get_or_init(|| {
        let lists = [
            (crate::query::macro_exts("video").unwrap_or(""), Category::Video),
            (crate::query::macro_exts("pic").unwrap_or(""), Category::Image),
            (crate::query::macro_exts("audio").unwrap_or(""), Category::Audio),
            (crate::query::macro_exts("doc").unwrap_or(""), Category::Document),
            (crate::query::macro_exts("zip").unwrap_or(""), Category::Archive),
            // Depois de "doc": código e programas têm a palavra final (doc inclui .rs, .js...).
            (CODE, Category::Code),
            (PROGRAM, Category::Program),
            (SYSTEM_EXT, Category::System),
        ];
        let mut map = HashMap::new();
        for (list, cat) in lists {
            for ext in list.split(';').filter(|e| !e.is_empty()) {
                map.insert(ext, cat);
            }
        }
        map
    })
}

/// Categoria de um arquivo pelo nome.
pub fn category(name: &str) -> Category {
    if SYSTEM_FILES.iter().any(|s| s.eq_ignore_ascii_case(name)) {
        return Category::System;
    }
    let Some((_, ext)) = name.rsplit_once('.') else { return Category::Other };
    let mut buf = [0u8; 12];
    if ext.is_empty() || ext.len() > buf.len() {
        return Category::Other;
    }
    buf[..ext.len()].copy_from_slice(ext.as_bytes());
    buf[..ext.len()].make_ascii_lowercase();
    std::str::from_utf8(&buf[..ext.len()]).ok().and_then(|e| by_ext().get(e).copied()).unwrap_or(Category::Other)
}

/// Totais e filhos de cada entrada de um volume.
pub struct Sizes {
    /// Bytes (arquivo: o que ele ocupa; pasta: soma de tudo abaixo).
    pub size: Vec<u64>,
    /// Arquivos abaixo (arquivo: 1; fora da árvore: 0).
    pub files: Vec<u32>,
    /// Categoria de cada arquivo (índice em [`Category::FILES`]).
    cat: Vec<u8>,
    offsets: Vec<u32>,
    children: Vec<u32>,
}

impl Sizes {
    pub fn build(vol: &Volume) -> Self {
        let n = vol.entries.len();
        let root = vol.root_idx as usize;
        let mut depth = vec![u32::MAX - 1; n]; // MAX-1 = ainda não calculado
        if root < n {
            depth[root] = 0;
        }
        let mut chain = Vec::new();
        for i in 0..n {
            if depth[i] != u32::MAX - 1 || !vol.entries[i].used() {
                continue;
            }
            chain.clear();
            let mut cur = i;
            let base = loop {
                if depth[cur] != u32::MAX - 1 {
                    break depth[cur];
                }
                chain.push(cur);
                let parent = vol.entries[cur].parent;
                if parent == NO_PARENT || parent as usize >= n || !vol.entries[parent as usize].used() || chain.len() as u32 > MAX_DEPTH {
                    break UNREACHABLE;
                }
                cur = parent as usize;
            };
            for (k, &c) in chain.iter().rev().enumerate() {
                depth[c] = if base == UNREACHABLE { UNREACHABLE } else { base + k as u32 + 1 };
            }
        }
        let reachable = |i: usize| vol.entries[i].used() && depth[i] < UNREACHABLE - 1 && i != root;

        // Ordem da mais funda para a mais rasa (counting sort pela profundidade).
        let max_depth = (0..n).filter(|&i| reachable(i)).map(|i| depth[i]).max().unwrap_or(0) as usize;
        let mut bucket = vec![0u32; max_depth + 2];
        for i in (0..n).filter(|&i| reachable(i)) {
            bucket[depth[i] as usize] += 1;
        }
        let mut start = vec![0u32; max_depth + 2];
        for d in (0..=max_depth).rev() {
            start[d] = start[d + 1] + bucket[d + 1];
        }
        let mut order = vec![0u32; bucket.iter().map(|&b| b as usize).sum()];
        for i in (0..n).filter(|&i| reachable(i)) {
            let d = depth[i] as usize;
            order[start[d] as usize] = i as u32;
            start[d] += 1;
        }

        let mut size = vec![0u64; n];
        let mut files = vec![0u32; n];
        let mut count = vec![0u32; n + 1];
        for &i in &order {
            let e = &vol.entries[i as usize];
            if !e.is_dir() {
                size[i as usize] += vol.on_disk(i, e);
                files[i as usize] += 1;
            }
            let p = e.parent as usize;
            size[p] += size[i as usize];
            files[p] += files[i as usize];
            count[p] += 1;
        }

        // CSR: uma ordenação paralela de (pai, maior primeiro) no lugar de uma por pasta.
        let mut pairs: Vec<(u32, std::cmp::Reverse<u64>, u32)> =
            order.par_iter().map(|&i| (vol.entries[i as usize].parent, std::cmp::Reverse(size[i as usize]), i)).collect();
        pairs.par_sort_unstable();
        let mut offsets = vec![0u32; n + 1];
        for i in 0..n {
            offsets[i + 1] = offsets[i] + count[i];
        }
        let children: Vec<u32> = pairs.into_par_iter().map(|(_, _, i)| i).collect();
        let cat: Vec<u8> = vol
            .entries
            .par_iter()
            .map(|e| if e.used() && !e.is_dir() { category(vol.name(e)) as u8 } else { Category::Other as u8 })
            .collect();
        Sizes { size, files, cat, offsets, children }
    }

    pub fn children(&self, idx: u32) -> &[u32] {
        let i = idx as usize;
        match (self.offsets.get(i), self.offsets.get(i + 1)) {
            (Some(&a), Some(&b)) => &self.children[a as usize..b as usize],
            _ => &[],
        }
    }

    /// Entrada pelo caminho relativo à raiz do volume (`pasta\sub`), sem diferenciar maiúsculas.
    pub fn find(&self, vol: &Volume, rel: &str) -> Option<u32> {
        let mut cur = vol.root_idx;
        for part in rel.split(['\\', '/']).filter(|p| !p.is_empty()) {
            cur = *self.children(cur).iter().find(|&&c| vol.get(c).is_some_and(|e| vol.name(e).eq_ignore_ascii_case(part)))?;
        }
        Some(cur)
    }

    /// Árvore a partir de `focus`, expandindo sempre a maior pasta ainda fechada
    /// até `budget` nós. O que não coube vira `rest` (bytes e quantidade de itens);
    /// o que `excluded` esconde (as exclusões da busca) vira `hidden`, sem nome.
    pub fn tree(&self, vol: &Volume, focus: u32, budget: usize, excluded: &dyn Fn(u32) -> bool) -> SpaceNode {
        struct B {
            idx: u32,
            kids: Vec<usize>,
            rest: Option<Rest>,
            hidden: Option<Rest>,
        }
        let add = |slot: &mut Option<Rest>, size: u64| {
            let r = slot.get_or_insert(Rest { size: 0, count: 0 });
            r.size += size;
            r.count += 1;
        };
        let mut arena = vec![B { idx: focus, kids: Vec::new(), rest: None, hidden: None }];
        let mut heap = BinaryHeap::from([(self.size[focus as usize], 0usize)]);
        let mut nodes = 1;
        while let Some((_, at)) = heap.pop() {
            if nodes >= budget {
                break;
            }
            for &c in self.children(arena[at].idx) {
                let size = self.size[c as usize];
                if excluded(c) {
                    add(&mut arena[at].hidden, size);
                } else if size == 0 || nodes >= budget {
                    add(&mut arena[at].rest, size);
                } else {
                    let id = arena.len();
                    arena.push(B { idx: c, kids: Vec::new(), rest: None, hidden: None });
                    arena[at].kids.push(id);
                    nodes += 1;
                    if !self.children(c).is_empty() {
                        heap.push((size, id));
                    }
                }
            }
        }
        fn emit(s: &Sizes, vol: &Volume, arena: &mut [B], at: usize) -> SpaceNode {
            let idx = arena[at].idx;
            let kids = std::mem::take(&mut arena[at].kids);
            let e = vol.get(idx);
            let dir = e.is_none_or(|e| e.is_dir());
            let name = if idx == vol.root_idx { vol.root.clone() } else { e.map(|e| vol.name(e).to_owned()).unwrap_or_default() };
            SpaceNode {
                cat: if dir { Category::Folder } else { category(&name) },
                name,
                size: s.size[idx as usize],
                files: s.files[idx as usize] as u64,
                dir,
                children: kids.into_iter().map(|k| emit(s, vol, arena, k)).collect(),
                rest: arena[at].rest.take(),
                hidden: arena[at].hidden.take(),
            }
        }
        emit(self, vol, &mut arena, 0)
    }

    /// Bytes e arquivos por categoria abaixo de `focus` (exato).
    pub fn categories(&self, vol: &Volume, focus: u32) -> Vec<CategoryTotal> {
        let mut totals = [(0u64, 0u64); Category::FILES.len()];
        let mut add = |i: u32| {
            if let Some(e) = vol.get(i).filter(|e| !e.is_dir() && self.files[i as usize] == 1) {
                let t = &mut totals[self.cat[i as usize] as usize];
                t.0 += vol.on_disk(i, e);
                t.1 += 1;
            }
        };
        if focus == vol.root_idx {
            // Unidade inteira: todo arquivo alcançável (files == 1), sem percorrer a árvore.
            (0..vol.entries.len() as u32).for_each(&mut add);
        } else {
            let mut stack = vec![focus];
            while let Some(i) = stack.pop() {
                add(i);
                stack.extend_from_slice(self.children(i));
            }
        }
        let mut out: Vec<CategoryTotal> = Category::FILES
            .iter()
            .zip(totals)
            .filter(|(_, (_, files))| *files > 0)
            .map(|(&category, (size, files))| CategoryTotal { category, size, files })
            .collect();
        out.sort_by_key(|c| std::cmp::Reverse(c.size));
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rest {
    pub size: u64,
    /// Itens (arquivos e pastas) agrupados.
    pub count: u64,
}

/// Um item da árvore de espaço.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpaceNode {
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub dir: bool,
    pub cat: Category,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SpaceNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<Rest>,
    /// Itens que as exclusões da busca escondem: contam no tamanho, sem nome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Rest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryTotal {
    pub category: Category,
    pub size: u64,
    pub files: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Method, ATTR_DIRECTORY};

    /// C:\ { a\ { big.mp4 (100), x.rs (5), sub\ { y.jpg (20) } }, b.zip (50), pagefile.sys (30), vazio.txt (0) }
    fn vol() -> Volume {
        let mut v = Volume::new("C:", Method::Mft, 5);
        v.set(10, 5, "a", ATTR_DIRECTORY);
        v.set(11, 10, "big.mp4", 0);
        v.set(12, 10, "x.rs", 0);
        v.set(13, 10, "sub", ATTR_DIRECTORY);
        v.set(14, 13, "y.jpg", 0);
        v.set(15, 5, "b.zip", 0);
        v.set(16, 5, "pagefile.sys", 0);
        v.set(17, 5, "vazio.txt", 0);
        v.set(30, 99, "orfao.bin", 0); // pai inexistente
        for (i, s) in [(11, 100), (12, 5), (14, 20), (15, 50), (16, 30), (30, 999)] {
            v.set_meta(i, s, 1, 1);
        }
        v
    }

    #[test]
    fn totals_and_children_bottom_up() {
        let v = vol();
        let s = Sizes::build(&v);
        assert_eq!(s.size[5], 205, "órfão fora do total");
        assert_eq!(s.files[5], 6);
        assert_eq!((s.size[10], s.files[10]), (125, 3));
        assert_eq!(s.size[13], 20);
        assert_eq!(s.children(5), &[10, 15, 16, 17], "do maior para o menor");
        assert_eq!(s.children(10), &[11, 13, 12]);
        assert!(s.children(30).is_empty());
        assert_eq!(s.find(&v, r"A\SUB"), Some(13));
        assert_eq!(s.find(&v, ""), Some(5));
        assert_eq!(s.find(&v, r"a\nada"), None);
    }

    #[test]
    fn sparse_files_count_what_they_occupy_not_their_declared_size() {
        use crate::index::ATTR_SPARSE;
        let mut v = vol();
        v.set(18, 5, "vm.vhdx", ATTR_SPARSE);
        v.set_meta(18, 1 << 40, 1, 1);
        assert_eq!(Sizes::build(&v).size[5], 205 + (1 << 40), "sem a medida, vale o declarado");
        v.set_on_disk(18, 7);
        let s = Sizes::build(&v);
        assert_eq!(s.size[5], 212);
        assert_eq!(s.categories(&v, 5).iter().map(|c| c.size).sum::<u64>(), 212);
        // O registro é reaproveitado por outro arquivo: a medida antiga não pode sobrar.
        v.remove(18);
        v.set(18, 5, "novo.bin", ATTR_SPARSE);
        v.set_meta(18, 9, 1, 1);
        assert_eq!(Sizes::build(&v).size[5], 214);
    }

    #[test]
    fn tree_respects_the_budget() {
        let v = vol();
        let s = Sizes::build(&v);
        let none = |_: u32| false;
        let full = s.tree(&v, 5, 100, &none);
        assert_eq!(full.name, "C:");
        assert_eq!(full.size, 205);
        assert_eq!(full.children.len(), 3, "arquivo vazio não vira retângulo");
        assert_eq!(full.rest, Some(Rest { size: 0, count: 1 }));
        assert_eq!(full.children[0].children.len(), 3);
        assert_eq!(full.children[0].children[1].children[0].name, "y.jpg");

        let small = s.tree(&v, 5, 3, &none);
        assert_eq!(small.children.len(), 2);
        assert_eq!(small.rest, Some(Rest { size: 30, count: 2 }));
        assert!(small.children[0].children.is_empty(), "orçamento acabou antes de abrir a");
        assert_eq!(small.children[0].size, 125);

        let sub = s.tree(&v, 10, 100, &none);
        assert_eq!((sub.name.as_str(), sub.size, sub.dir), ("a", 125, true));

        // Pasta excluída da busca: conta no tamanho, mas sem nome nem conteúdo.
        let hide_a = |i: u32| i == 10;
        let masked = s.tree(&v, 5, 100, &hide_a);
        assert_eq!(masked.size, 205);
        assert!(masked.children.iter().all(|c| c.name != "a"));
        assert_eq!(masked.hidden, Some(Rest { size: 125, count: 1 }));
    }

    #[test]
    fn categories_by_extension_and_name() {
        assert_eq!(category("Filme.MKV"), Category::Video);
        assert_eq!(category("main.rs"), Category::Code);
        assert_eq!(category("relatorio.pdf"), Category::Document);
        assert_eq!(category("setup.exe"), Category::Program);
        assert_eq!(category("pagefile.sys"), Category::System);
        assert_eq!(category("Windows de teste.vhdx"), Category::System);
        assert_eq!(category("README"), Category::Other);
        let v = vol();
        let s = Sizes::build(&v);
        let cats = s.categories(&v, 5);
        assert_eq!(cats[0], CategoryTotal { category: Category::Video, size: 100, files: 1 });
        assert_eq!(cats.iter().map(|c| c.size).sum::<u64>(), 205);
        assert_eq!(s.categories(&v, 13), vec![CategoryTotal { category: Category::Image, size: 20, files: 1 }]);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::index::{Method, ATTR_DIRECTORY};

    /// `cargo test --release -p buscaultra-core space::bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn build_on_millions_of_entries() {
        const N: u32 = 6_800_000;
        let mut v = Volume::new("C:", Method::Mft, 5);
        // Árvore de ~10% pastas, com profundidade variada (pai sempre anterior).
        let mut seed = 0x2545F4914F6CDD1Du64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut dirs = vec![5u32];
        for i in 6..N {
            let parent = dirs[(rnd() % dirs.len() as u64) as usize];
            if i % 10 == 0 {
                v.set(i, parent, "pasta", ATTR_DIRECTORY);
                dirs.push(i);
            } else {
                v.set(i, parent, "arquivo.dat", 0);
                v.set_meta(i, rnd() % 10_000_000, 1, 1);
            }
        }
        let t = std::time::Instant::now();
        let s = Sizes::build(&v);
        let build = t.elapsed();
        let t = std::time::Instant::now();
        let tree = s.tree(&v, 5, 20_000, &|_| false);
        let tree_t = t.elapsed();
        let t = std::time::Instant::now();
        let cats = s.categories(&v, 5);
        let cats_t = t.elapsed();
        let json = serde_json::to_vec(&tree).unwrap().len();
        println!("build {build:?} · tree {tree_t:?} · categories {cats_t:?} · json {} KB · {} categorias", json / 1024, cats.len());
    }
}
