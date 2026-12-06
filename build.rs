//! Build script: on Windows the CrateDeck icon, product name and
//! description are embedded into the .exe. Ableton Link (C++ headers plus one
//! C++ file of the official C extension) is compiled with `cc` when the
//! submodule `third_party/link` is there – no CMake, no libclang.

use std::path::Path;

fn main() {
    build_link();
    println!("cargo:rerun-if-changed=assets/branding/cratedeck.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

/// Compile Ableton Link's C extension (`abl_link`) with the C++ compiler Rust
/// builds already need. The platform settings are those of Link's own
/// `cmake_include/ConfigureAbletonLink.cmake`. Without the submodule the
/// build goes on without Link (`cfg(has_link)` stays off).
fn build_link() {
    println!("cargo:rustc-check-cfg=cfg(has_link)");
    println!("cargo:rerun-if-changed=third_party/link/extensions/abl_link/src/abl_link.cpp");
    let root = Path::new("third_party/link");
    let header = root.join("include/ableton/Link.hpp");
    let asio = root.join("modules/asio-standalone/asio/include/asio.hpp");
    let src = root.join("extensions/abl_link/src/abl_link.cpp");
    if !header.is_file() || !asio.is_file() || !src.is_file() {
        println!(
            "cargo:warning=Ableton Link ist in diesem Build nicht enthalten: third_party/link fehlt (git submodule update --init --recursive)"
        );
        return;
    }
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mut b = cc::Build::new();
    b.cpp(true)
        .std("c++17")
        .file(&src)
        .include(root.join("include"))
        .include(root.join("extensions/abl_link/include"))
        .include(root.join("modules/asio-standalone/asio/include"))
        .warnings(false);
    match os.as_str() {
        "windows" => {
            b.define("LINK_PLATFORM_WINDOWS", "1")
                .define("INCL_EXTRA_HTON_FUNCTIONS", "1")
                .define("_WIN32_WINNT", "0x0601")
                .define("NOMINMAX", None);
            for l in ["ws2_32", "iphlpapi", "winmm"] {
                println!("cargo:rustc-link-lib={l}");
            }
        }
        "macos" => {
            b.define("LINK_PLATFORM_UNIX", "1")
                .define("LINK_PLATFORM_MACOSX", "1");
        }
        _ => {
            b.define("LINK_PLATFORM_UNIX", "1")
                .define("LINK_PLATFORM_LINUX", "1");
            println!("cargo:rustc-link-lib=atomic");
            println!("cargo:rustc-link-lib=pthread");
        }
    }
    b.compile("abl_link");
    if os == "macos" {
        println!("cargo:rustc-link-lib=c++");
    } else if os != "windows" {
        println!("cargo:rustc-link-lib=stdc++");
    }
    println!("cargo:rustc-cfg=has_link");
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
