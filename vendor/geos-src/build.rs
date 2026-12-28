fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=source/Version.txt");

    if !std::path::Path::new("source/CMakeLists.txt").exists() {
        panic!(
            "\n\nThe GEOS sources are missing from vendor/geos-src/source.\n\
             Run `tools/fetch-geos.sh` from the repository root, then build again.\n\n"
        );
    }

    let mut config = cmake::Config::new("source");
    // Rust's `-C target-feature=+crt-static` (Windows builds that need no
    // Visual C++ runtime installed): GEOS must use the same runtime.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default().split(',').any(|f| f == "crt-static")
    {
        config.define("CMAKE_POLICY_DEFAULT_CMP0091", "NEW").define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreaded");
    }
    let libgeos = config
        .define("BUILD_BENCHMARKS", "OFF")
        .define("BUILD_TESTING", "OFF")
        .define("BUILD_DOCUMENTATION", "OFF")
        .define("BUILD_GEOSOP", "OFF")
        .define("CMAKE_INSTALL_LIBDIR", "lib")
        .define("BUILD_SHARED_LIBS", "OFF")
        .profile("Release")
        .build();

    println!("cargo:lib=geos_c");
    println!("cargo:lib=geos");

    let search_path = format!("{}/lib", libgeos.display());
    assert!(std::path::Path::new(&search_path).exists());
    println!("cargo:search={}", search_path);
}
