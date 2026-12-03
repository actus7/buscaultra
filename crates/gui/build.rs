//! Ícone e versão no executável do Windows.
fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico").set("ProductName", "BuscaUltra").set("FileDescription", "BuscaUltra")
            .set("CompanyName", "Alex Schmitt")
            .set("LegalCopyright", "© 2026 Alex Schmitt · PolyForm Noncommercial 1.0.0");
        res.compile().expect("recursos do Windows (ícone)");
    }
}
