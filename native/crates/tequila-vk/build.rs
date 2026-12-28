//! Links dxil-spirv's C API (`dxil_spirv_c.h`) for the `dxil` feature.
//!
//! The C++ project is not vendored under `native/third-party` yet, so the build looks for an already
//! built shared library instead, in `TEQUILA_DXIL_SPIRV_DIR`:
//!
//! ```sh
//! cmake --build ~/scratch/dxil-spirv/build --target dxil-spirv-c-shared -j8
//! TEQUILA_DXIL_SPIRV_DIR=~/scratch/dxil-spirv/build \
//!     cargo build -p tequila-vk --features dxil
//! ```
//!
//! On Linux the build adds an `rpath` so a binary runs without `LD_LIBRARY_PATH`; on Windows the
//! `dxil-spirv-c-shared.dll` has to stand next to the program that uses it.

fn main() {
    println!("cargo:rerun-if-env-changed=TEQUILA_DXIL_SPIRV_DIR");
    if std::env::var_os("CARGO_FEATURE_DXIL").is_none() {
        return;
    }
    let dir = std::env::var("TEQUILA_DXIL_SPIRV_DIR").unwrap_or_else(|_| {
        panic!(
            "the `dxil` feature needs TEQUILA_DXIL_SPIRV_DIR: the directory holding \
             libdxil-spirv-c-shared and dxil_spirv_c.h (build it with \
             `cmake --build <dxil-spirv>/build --target dxil-spirv-c-shared`)"
        )
    });
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=dylib=dxil-spirv-c-shared");
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target != "windows" {
        // A binary in `target/debug` finds the library where it was built.
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
}
