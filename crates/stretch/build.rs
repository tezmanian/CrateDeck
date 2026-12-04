//! Compiles the header-only Signalsmith Stretch library through a small C
//! wrapper (`cpp/wrapper.cpp`). The Rust declarations are written by hand in
//! `src/lib.rs`, so no bindgen/libclang is required.

fn main() {
    println!("cargo::rerun-if-changed=cpp/wrapper.cpp");
    println!("cargo::rerun-if-changed=cpp/wrapper.h");
    println!("cargo::rerun-if-changed=cpp/signalsmith-stretch/signalsmith-stretch.h");
    let mut build = cc::Build::new();
    build
        .file("cpp/wrapper.cpp")
        .include("cpp")
        .include("cpp/signalsmith-stretch")
        .cpp(true)
        .std("c++14")
        // The DSP must be fast even in debug builds of the app.
        .opt_level(3)
        .warnings(false);
    if build.get_compiler().is_like_msvc() {
        build.flag("/EHsc");
    }
    build.compile("signalsmith-stretch");
}
