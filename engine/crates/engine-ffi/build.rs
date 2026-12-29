use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set"));
    let native_dir = manifest_dir
        .join("..")
        .join("..")
        .join("native")
        .join("engine");
    let cpp = native_dir.join("engine.cpp");
    let header = native_dir.join("factoryboy_engine.h");

    println!("cargo:rerun-if-changed={}", cpp.display());
    println!("cargo:rerun-if-changed={}", header.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file(&cpp)
        .include(&native_dir)
        .flag_if_supported("-std=c++20")
        .flag_if_supported("-fno-exceptions")
        .flag_if_supported("-fno-rtti")
        .flag_if_supported("-Wall")
        .flag_if_supported("-Wextra")
        .flag_if_supported("-Werror");
    // engine.cpp is pure and references no C++ standard library symbols
    // (no STL, allocation, exceptions, or RTTI). Skipping the C++ stdlib link
    // keeps the resulting binary free of libstdc++/libgcc runtime DLL needs.
    build.cpp_link_stdlib(None);
    build.compile("factoryboy_engine");
}
