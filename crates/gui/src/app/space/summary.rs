//! Destaques da pasta em foco: as maiores pastas filhas e os maiores arquivos da árvore recebida.
//! Calculado uma vez por resposta do serviço, nunca por quadro.

use buscaultra_core::space::SpaceNode;

use super::style::child_path;

/// Quantos itens aparecem em cada lista de destaques.
pub const TOP_N: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Pastas filhas da pasta em foco, da maior para a menor.
    pub folders: Vec<Highlight>,
    /// Arquivos de toda a árvore recebida, da maior para a menor.
    pub files: Vec<Highlight>,
}

/// Monta os destaques de `root` (caminho `base`).
pub fn summarize(root: &SpaceNode, base: &str) -> Summary {
    let mut folders: Vec<Highlight> = root
        .children
        .iter()
        .filter(|c| c.dir)
        .map(|c| highlight(c, base))
        .collect();
    folders.sort_by_key(|x| std::cmp::Reverse(x.size));
    folders.truncate(TOP_N);

    let mut files = Vec::new();
    let mut stack: Vec<(&SpaceNode, String)> = root
        .children
        .iter()
        .map(|c| (c, child_path(base, &c.name)))
        .collect();
    while let Some((node, path)) = stack.pop() {
        if node.dir {
            stack.extend(
                node.children
                    .iter()
                    .map(|c| (c, child_path(&path, &c.name))),
            );
        } else {
            files.push(Highlight {
                name: node.name.clone(),
                path,
                size: node.size,
            });
        }
    }
    files.sort_by_key(|x| std::cmp::Reverse(x.size));
    files.truncate(TOP_N);
    Summary { folders, files }
}

fn highlight(node: &SpaceNode, base: &str) -> Highlight {
    Highlight {
        name: node.name.clone(),
        path: child_path(base, &node.name),
        size: node.size,
    }
}

#[cfg(test)]
mod tests {
    use super::super::style::leaf_node;
    use super::*;

    fn folder(name: &str, size: u64, children: Vec<SpaceNode>) -> SpaceNode {
        SpaceNode {
            children,
            ..leaf_node(name, size, true)
        }
    }

    #[test]
    fn folders_are_direct_children_sorted_and_capped() {
        let kids: Vec<SpaceNode> = (1..=7)
            .map(|i| folder(&format!("p{i}"), i * 10, vec![]))
            .collect();
        let root = folder("root", 280, kids);
        let s = summarize(&root, r"C:\");
        let names: Vec<&str> = s.folders.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["p7", "p6", "p5", "p4", "p3"]);
        assert_eq!(s.folders[0].path, r"C:\p7");
    }

    #[test]
    fn files_come_from_the_whole_tree_with_full_paths() {
        let deep = leaf_node("deep.iso", 900, false);
        let sub = folder("sub", 900, vec![deep]);
        let root = folder(
            "root",
            1000,
            vec![
                sub,
                leaf_node("small.txt", 5, false),
                leaf_node("mid.zip", 100, false),
            ],
        );
        let s = summarize(&root, r"C:\Users");
        assert_eq!(s.files[0].path, r"C:\Users\sub\deep.iso");
        assert_eq!(s.files[1].name, "mid.zip");
        assert!(s.folders.iter().all(|h| h.name == "sub"));
    }

    #[test]
    fn empty_tree_gives_empty_lists() {
        let s = summarize(&leaf_node("x", 0, true), "C:");
        assert_eq!(s, Summary::default());
    }
}
