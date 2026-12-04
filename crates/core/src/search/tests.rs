use super::*;
use crate::index::{ATTR_DIRECTORY, Index, Method, Volume, read, write};
use crate::query::SearchOptions;
use std::cmp::Ordering;
use std::sync::{Arc, RwLock};
fn idx() -> Index {
    let mut v = Volume::new("C:", Method::Walk, 0);
    v.set(1, 0, "Users", ATTR_DIRECTORY);
    v.set(2, 1, "Ana", ATTR_DIRECTORY);
    v.set(3, 2, "Relatório Final.PDF", 0);
    v.set_meta(3, 3 << 20, 0, 0);
    v.set(4, 2, "musica10.mp3", 0);
    v.set(5, 2, "musica2.mp3", 0);
    v.set(6, 1, "musica2.mp3", 0);
    v.set(7, 0, "node_modules", ATTR_DIRECTORY);
    v.set(8, 7, "lixo.js", 0);
    let i = Index::new();
    i.put_volume(Arc::new(RwLock::new(v)));
    i
}

fn names(i: &Index, q: &str) -> Vec<String> {
    names_opts(i, q, &SearchOptions::default(), SortField::Name)
}
fn names_opts(i: &Index, q: &str, o: &SearchOptions, s: SortField) -> Vec<String> {
    let out = execute(i, q, o, &[(s, false)], &content_filter_plain).unwrap();
    rows(i, &out.ids).into_iter().map(|r| r.name).collect()
}

#[test]
fn basic_queries() {
    let i = idx();
    assert_eq!(names(&i, "relat"), vec!["Relatório Final.PDF"]);
    assert_eq!(
        names(&i, "*.mp3"),
        vec!["musica2.mp3", "musica2.mp3", "musica10.mp3"]
    );
    assert_eq!(
        names(&i, "musica*"),
        vec!["musica2.mp3", "musica2.mp3", "musica10.mp3"]
    );
    assert_eq!(names(&i, "*FINAL*"), vec!["Relatório Final.PDF"]);
    assert_eq!(names(&i, "m*3").len(), 3);
    assert_eq!(names(&i, "mp3 !10"), vec!["musica2.mp3", "musica2.mp3"]);
    assert_eq!(names(&i, r"users\ana\ mp3").len(), 2);
    assert_eq!(names(&i, "size:>1mb"), vec!["Relatório Final.PDF"]);
    assert_eq!(names(&i, "folder:"), vec!["Ana", "node_modules", "Users"]);
    assert_eq!(names(&i, "dupe: mp3"), vec!["musica2.mp3", "musica2.mp3"]);
    assert_eq!(names(&i, r"parent:c:\users"), vec!["Ana", "musica2.mp3"]);
    assert_eq!(names(&i, "depth:1"), vec!["node_modules", "Users"]);
    assert_eq!(names(&i, "audio:").len(), 3);
    assert_eq!(names(&i, "ww:final"), vec!["Relatório Final.PDF"]);
    assert!(names(&i, "ww:fin").is_empty());
    let case = SearchOptions {
        match_case: true,
        ..Default::default()
    };
    assert!(names_opts(&i, "relatório", &case, SortField::Name).is_empty());
    let rx = SearchOptions {
        regex: true,
        ..Default::default()
    };
    assert_eq!(
        names_opts(&i, r"^musica\d\.", &rx, SortField::Name),
        vec!["musica2.mp3", "musica2.mp3"]
    );
}

#[test]
fn precomputed_order_matches_direct_sort() {
    let i = idx();
    let before = names(&i, "");
    i.rebuild_name_order();
    assert_eq!(names(&i, ""), before);
    // item novo (sem posição calculada) entra no lugar certo
    let v = i.volumes()[0].clone();
    write(&v).set(20, 0, "musica3.mp3", 0);
    assert_eq!(
        names(&i, "*.mp3"),
        vec!["musica2.mp3", "musica2.mp3", "musica3.mp3", "musica10.mp3"]
    );
    let s = names_opts(&i, "", &SearchOptions::default(), SortField::Path);
    assert_eq!(s.first().unwrap(), "musica3.mp3");
}

#[test]
fn exclusions_and_sort() {
    let i = idx();
    i.set_filters(&["*\\node_modules".into()], false, false);
    assert!(names(&i, "lixo").is_empty());
    assert!(names(&i, "node_modules").is_empty());
    let s = names_opts(&i, "file:", &SearchOptions::default(), SortField::Size);
    assert_eq!(s.last().unwrap(), "Relatório Final.PDF");
    let r = rows(
        &i,
        &execute(
            &i,
            "relat",
            &SearchOptions::default(),
            &[(SortField::Name, false)],
            &content_filter_plain,
        )
        .unwrap()
        .ids,
    );
    assert_eq!(r[0].full_path(), r"C:\Users\Ana\Relatório Final.PDF");
}

#[test]
fn rejects_global_filters_inside_or_and_not() {
    let i = idx();
    for q in ["!content:teste", "<dupe: | *.pdf>"] {
        assert!(
            execute(
                &i,
                q,
                &SearchOptions::default(),
                &[(SortField::Name, false)],
                &content_filter_plain
            )
            .is_err()
        );
    }
}

#[test]
fn combines_regex_with_metadata_filters() {
    let i = idx();
    let opts = SearchOptions {
        regex: true,
        ..Default::default()
    };
    let result = execute_with_filter(
        &i,
        "^relat",
        Some("ext:pdf size:>1mb"),
        &opts,
        &[(SortField::Name, false)],
        &content_filter_plain,
    )
    .unwrap();
    assert_eq!(result.ids.len(), 1);
    let result = execute_with_filter(
        &i,
        "^relat",
        Some("ext:pdf size:<1mb"),
        &opts,
        &[(SortField::Name, false)],
        &content_filter_plain,
    )
    .unwrap();
    assert!(result.ids.is_empty());
    let result = execute_with_filter(
        &i,
        "mp3 | relat",
        Some("ext:pdf"),
        &SearchOptions::default(),
        &[(SortField::Name, false)],
        &content_filter_plain,
    )
    .unwrap();
    assert_eq!(rows(&i, &result.ids)[0].name, "Relatório Final.PDF");
    assert_eq!(result.ids.len(), 1);
}

#[test]
fn folder_filter_is_not_highlighted() {
    let i = idx();
    let result = execute_with_filter(
        &i,
        "musica",
        Some(r#""C:\Users\Ana\""#),
        &SearchOptions::default(),
        &[(SortField::Name, false)],
        &content_filter_plain,
    )
    .unwrap();
    assert_eq!(result.ids.len(), 2);
    assert!(
        result.highlights.iter().all(|h| !h.contains("ana")),
        "{:?}",
        result.highlights
    );
    assert!(
        result.highlights.iter().any(|h| h == "musica"),
        "{:?}",
        result.highlights
    );
}

#[test]
fn content_hint_prunes_before_reading() {
    struct Hint;
    impl ContentHint for Hint {
        fn pruner(&self, _: &[ContentTerm]) -> Option<Pruner<'_>> {
            // 4 candidato, 5 descartado, 6 fora do índice.
            Some(Box::new(|_, i| match i {
                4 => Coverage::Candidate,
                5 => Coverage::Rejected,
                _ => Coverage::Uncovered,
            }))
        }
    }
    let i = idx();
    let volume = i.volumes()[0].clone();
    {
        let mut v = write(&volume);
        for (n, parent, name) in [(4, 2, "a.txt"), (5, 2, "b.txt"), (6, 1, "c.txt")] {
            v.set(n, parent, name, 0);
            v.set_meta(n, 10, 0, 0);
        }
    }
    i.set_content_hint(Arc::new(Hint));
    let id = read(&volume).id;
    let read_all = |_: &[ContentTerm], c: Vec<(ResultId, String)>| c;
    let mut r = execute(
        &i,
        "ext:txt content:teste",
        &SearchOptions::default(),
        &[(SortField::Name, false)],
        &read_all,
    )
    .unwrap();
    r.ids.sort();
    assert_eq!(r.ids, vec![pack(id, 4), pack(id, 6)]);
    let r = execute(
        &i,
        "content:teste",
        &SearchOptions::default(),
        &[(SortField::Name, false)],
        &read_all,
    )
    .unwrap();
    assert_eq!(r.ids, vec![pack(id, 4)]);
}

#[test]
fn content_results_are_revalidated_after_index_changes() {
    let i = idx();
    let volume = i.volumes()[0].clone();
    {
        let mut v = write(&volume);
        for (n, name) in [(4, "a.txt"), (5, "b.txt")] {
            v.set(n, 2, name, 0);
            v.set_meta(n, 10, 0, 0);
        }
        v.set(6, 1, "c.txt", 0);
        v.set_meta(6, 10, 0, 0);
    }
    let read_content = |_: &[ContentTerm], candidates: Vec<(ResultId, String)>| {
        let mut v = write(&volume);
        v.set(4, 2, "renomeado.log", 0);
        v.remove(6);
        i.bump();
        candidates
    };
    let result = execute(
        &i,
        "ext:txt content:teste",
        &SearchOptions::default(),
        &[(SortField::Name, false)],
        &read_content,
    )
    .unwrap();
    assert_eq!(result.generation, i.generation());
    assert_eq!(result.ids, vec![pack(read(&volume).id, 5)]);
}

#[test]
fn matches_unicode_content_in_utf8_and_utf16() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let text = "RELATÓRIO";
    let term = ContentTerm {
        text: "relatório".into(),
        case: false,
    };
    let mut utf16 = vec![0xFE, 0xFF];
    utf16.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    for bytes in [text.as_bytes(), &utf16] {
        std::fs::write(file.path(), bytes).unwrap();
        let path = file.path().to_str().unwrap();
        assert!(file_contains(path, std::slice::from_ref(&term)));
        assert!(!file_contains(
            path,
            &[ContentTerm {
                case: true,
                ..term.clone()
            }]
        ));
    }
}

#[test]
fn prefix_key_matches_natural_order() {
    let mut v = vec![
        "a10", "a2", "b", "a", "a02", "a1b", "z9", "10", "9", "ab", "a 1", "a-",
    ];
    let mut by_key = v.clone();
    v.sort_by(|a, b| natural_cmp(a, b));
    by_key.sort_by(|a, b| {
        prefix_key(a)
            .cmp(&prefix_key(b))
            .then_with(|| natural_cmp(a, b))
    });
    assert_eq!(v, by_key);
}

#[test]
fn natural_order() {
    assert_eq!(natural_cmp("a2", "a10"), Ordering::Less);
    assert_eq!(natural_cmp("a010", "a10"), Ordering::Equal);
    assert_eq!(natural_cmp("b", "a10"), Ordering::Greater);
}

#[test]
fn sorts_by_several_keys_in_priority_order() {
    let mut v = Volume::new("C:", Method::Walk, 0);
    v.set(2, 0, "b.txt", 0);
    v.set_meta(2, 10, 0, 0);
    v.set(3, 0, "a.txt", 0);
    v.set_meta(3, 10, 0, 0);
    v.set(4, 0, "c.txt", 0);
    v.set_meta(4, 5, 0, 0);
    let i = Index::new();
    i.put_volume(Arc::new(RwLock::new(v)));
    let by = |keys: &[(SortField, bool)]| -> Vec<String> {
        let out = execute(
            &i,
            "",
            &SearchOptions::default(),
            keys,
            &content_filter_plain,
        )
        .unwrap();
        rows(&i, &out.ids).into_iter().map(|r| r.name).collect()
    };
    assert_eq!(
        by(&[(SortField::Size, true), (SortField::Name, false)]),
        ["a.txt", "b.txt", "c.txt"]
    );
    assert_eq!(
        by(&[(SortField::Size, true), (SortField::Name, true)]),
        ["b.txt", "a.txt", "c.txt"]
    );
    assert_eq!(
        by(&[(SortField::Size, false), (SortField::Name, true)]),
        ["c.txt", "b.txt", "a.txt"]
    );
    assert_eq!(
        by(&[]),
        ["a.txt", "b.txt", "c.txt"],
        "sem chaves: nome crescente"
    );
}
