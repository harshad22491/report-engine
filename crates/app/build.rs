//! Puts the built page into the program. The page itself is not kept in git: `npm run build` in web/ makes it.
use std::path::PathBuf;
fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let page = root.join("../../web/dist/app.html");
    println!("cargo:rerun-if-changed={}", page.display());
    println!("cargo:rerun-if-changed=build.rs");
    let html = std::fs::read_to_string(&page).unwrap_or_else(|_| {
        "<!doctype html><title>Report engine</title><p>The screens are not built yet. Run <code>npm ci</code> and <code>npm run build</code> in web/, then build the app again.".into()
    });
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    if let Err(e) = std::fs::write(out.join("app.html"), html) {
        println!("cargo:warning=the page could not be put into the program: {e}");
        std::process::exit(1);
    }
}
