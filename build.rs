//! Build script: on Windows the CrateDeck icon, product name and
//! description are embedded into the .exe. Other systems need nothing here.

fn main() {
    println!("cargo:rerun-if-changed=assets/branding/cratedeck.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

#[cfg(windows)]
fn windows_resources() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/branding/cratedeck.ico")
        .set("ProductName", "CrateDeck")
        .set("FileDescription", "CrateDeck – DJ-Software")
        .set("InternalName", "cratedeck")
        .set("OriginalFilename", "cratedeck.exe");
    if let Err(e) = res.compile() {
        // Missing resource compiler: build without icon instead of failing.
        println!("cargo:warning=Windows-Ressourcen (Icon) nicht eingebettet: {e}");
    }
}

#[cfg(not(windows))]
fn windows_resources() {
    // Cross-compiling to Windows from another host: no resource compiler.
    println!("cargo:warning=Windows-Icon wird nur beim Bauen unter Windows eingebettet");
}
