//! DXIL to SPIR-V through dxil-spirv's C API.
//!
//! `docs/vulkan-route-plan.md` §4 and §10: do not write a translator. `dxil-spirv` (MIT) is the one
//! vkd3d-proton uses, and its current master converts all 38,269 programs of `render.pack` — the old
//! 2.76 build failed 1,112 of them in its legacy CFG structurizer, which upstream has since replaced.
//! This module is the smallest hand-written binding to `dxil_spirv_c.h` that can do that job:
//! parse a container, make a converter, say how many root constants and root descriptors the shader
//! expects, run it, take the words.
//!
//! **What is not here yet** (§5.3, §5.4 of the plan): the option set vkd3d-proton adds
//! (`libs/vkd3d-shader/dxil.c` in vkd3d-proton 3.2) and the binding remappers that turn D3D12 register
//! numbers into slots of the renderer's descriptor arrays. Without them a conversion succeeds and the
//! words are valid, but the names a program expects are registers, not slots. Those belong with the
//! binding plan in `Views`/`Plan`, not here.
//!
//! The library is loaded at run time (see `build.rs`): on Linux from `TEQUILA_DXIL_SPIRV_DIR`,
//! under Wine from `dxil-spirv-c-shared.dll` beside the program.

use std::ptr;

/// The stage a container holds, as dxil-spirv names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Hull,
    Domain,
    Geometry,
    Pixel,
    Compute,
    Intersection,
    ClosestHit,
    Miss,
    AnyHit,
    Callable,
    Mesh,
    Amplification,
    Library,
    Node,
    Unknown,
}

impl Stage {
    fn of(code: i32) -> Stage {
        match code {
            1 => Stage::Vertex,
            2 => Stage::Hull,
            3 => Stage::Domain,
            4 => Stage::Geometry,
            5 => Stage::Pixel,
            6 => Stage::Compute,
            7 => Stage::Intersection,
            8 => Stage::ClosestHit,
            9 => Stage::Miss,
            10 => Stage::AnyHit,
            11 => Stage::Callable,
            13 => Stage::Mesh,
            14 => Stage::Amplification,
            15 => Stage::Library,
            16 => Stage::Node,
            _ => Stage::Unknown,
        }
    }
}

/// How the shader's own binding plan is laid out, in D3D12's words: the words of root constants and
/// how many root descriptors (32- or 64-bit addresses) stand beside them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    pub constant_words: u32,
    pub descriptors: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// `dxil_spv_parse_dxil_blob` said the bytes are not a DXIL container it can read.
    Parse(i32),
    /// `dxil_spv_create_converter` or the conversion itself failed.
    Convert(i32),
    /// The conversion ran but there were no words to take.
    NoWords,
}

impl Error {
    /// What the code means, as `dxil_spirv_c.h` lists it.
    fn text(code: i32) -> &'static str {
        match code {
            0 => "no error",
            -1 => "out of memory",
            -2 => "generic error",
            -3 => "unsupported feature",
            -4 => "parser error",
            -5 => "failed validation",
            -6 => "invalid argument",
            -7 => "no data",
            _ => "unknown error",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Parse(code) => write!(
                f,
                "not a DXIL container dxil-spirv reads: {}",
                Error::text(*code)
            ),
            Error::Convert(code) => write!(f, "conversion failed: {} ({code})", Error::text(*code)),
            Error::NoWords => f.write_str("conversion succeeded but produced no SPIR-V"),
        }
    }
}

impl std::error::Error for Error {}

/// The version of the library that will be used, so a run log says which translator made the words.
pub fn version() -> (u32, u32, u32) {
    let (mut major, mut minor, mut patch) = (0, 0, 0);
    // SAFETY: three pointers to three integers of ours.
    unsafe { ffi::dxil_spv_get_version(&raw mut major, &raw mut minor, &raw mut patch) };
    (major, minor, patch)
}

/// Which stage a container holds, without converting it.
pub fn stage(container: &[u8]) -> Result<Stage, Error> {
    let blob = Blob::parse(container)?;
    // SAFETY: a live blob that outlives the call.
    let stage = Stage::of(unsafe { ffi::dxil_spv_parsed_blob_get_shader_stage(blob.0) });
    Ok(stage)
}

/// Converts one program and hands back its SPIR-V words.
pub fn to_spirv(container: &[u8], roots: Roots) -> Result<Vec<u32>, Error> {
    // The blob has to outlive the converter: dxil-spirv reads the module through it while running.
    let blob = Blob::parse(container)?;
    // SAFETY: a live blob of ours; both halves are freed by their guards, on every path.
    let mut raw = ptr::null_mut();
    let created = unsafe { ffi::dxil_spv_create_converter(blob.0, &raw mut raw) };
    if created != ffi::SUCCESS || raw.is_null() {
        return Err(Error::Convert(created));
    }
    let converter = Converter(raw);
    // SAFETY: a live converter, and plain numbers.
    unsafe {
        ffi::dxil_spv_converter_set_root_constant_word_count(converter.0, roots.constant_words);
        ffi::dxil_spv_converter_set_root_descriptor_count(converter.0, roots.descriptors);
    }
    converter.run()
}

/// A parsed container, freed when it goes out of scope.
///
/// Keep it alive as long as the converter made from it: the converter reads the module through it.
struct Blob(ffi::ParsedBlob);

impl Blob {
    fn parse(container: &[u8]) -> Result<Blob, Error> {
        let mut blob = ptr::null_mut();
        // SAFETY: the caller's bytes, read once; the blob is freed by this guard.
        let made = unsafe {
            ffi::dxil_spv_parse_dxil_blob(container.as_ptr().cast(), container.len(), &raw mut blob)
        };
        if made != ffi::SUCCESS || blob.is_null() {
            return Err(Error::Parse(made));
        }
        Ok(Blob(blob))
    }
}

impl Drop for Blob {
    fn drop(&mut self) {
        // SAFETY: made by `parse`, freed once.
        unsafe { ffi::dxil_spv_parsed_blob_free(self.0) };
    }
}

/// A converter, freed when it goes out of scope.
struct Converter(ffi::Converter);

impl Converter {
    fn run(&self) -> Result<Vec<u32>, Error> {
        // SAFETY: a live converter of ours; the words are copied out before the converter dies.
        unsafe {
            let ran = ffi::dxil_spv_converter_run(self.0);
            if ran != ffi::SUCCESS {
                return Err(Error::Convert(ran));
            }
            let mut compiled = ffi::CompiledSpirv {
                data: ptr::null(),
                size: 0,
            };
            let got = ffi::dxil_spv_converter_get_compiled_spirv(self.0, &raw mut compiled);
            if got != ffi::SUCCESS {
                return Err(Error::Convert(got));
            }
            if compiled.data.is_null() || compiled.size < 4 {
                return Err(Error::NoWords);
            }
            let bytes = std::slice::from_raw_parts(compiled.data.cast::<u8>(), compiled.size);
            Ok(bytes
                .chunks_exact(4)
                .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
                .collect())
        }
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: made by `to_spirv`, freed once.
        unsafe { ffi::dxil_spv_converter_free(self.0) };
    }
}

/// The C API of dxil-spirv, hand-written: the stable surface of `dxil_spirv_c.h`.
///
/// Only what is used is declared. `dxil_spv_bool` is an `int` in C, so `dxil_spv_result` and the rest
/// come across as `i32`.
mod ffi {
    use std::ffi::c_void;

    pub const SUCCESS: i32 = 0;

    #[repr(C)]
    pub struct ParsedBlobOpaque {
        _private: [u8; 0],
    }
    pub type ParsedBlob = *mut ParsedBlobOpaque;

    #[repr(C)]
    pub struct ConverterOpaque {
        _private: [u8; 0],
    }
    pub type Converter = *mut ConverterOpaque;

    #[repr(C)]
    pub struct CompiledSpirv {
        pub data: *const c_void,
        pub size: usize,
    }

    unsafe extern "C" {
        pub fn dxil_spv_get_version(major: *mut u32, minor: *mut u32, patch: *mut u32);

        pub fn dxil_spv_parse_dxil_blob(
            data: *const c_void,
            size: usize,
            blob: *mut ParsedBlob,
        ) -> i32;
        pub fn dxil_spv_parsed_blob_free(blob: ParsedBlob);
        pub fn dxil_spv_parsed_blob_get_shader_stage(blob: ParsedBlob) -> i32;

        pub fn dxil_spv_create_converter(blob: ParsedBlob, converter: *mut Converter) -> i32;
        pub fn dxil_spv_converter_free(converter: Converter);
        pub fn dxil_spv_converter_set_root_constant_word_count(converter: Converter, count: u32);
        pub fn dxil_spv_converter_set_root_descriptor_count(converter: Converter, count: u32);
        pub fn dxil_spv_converter_run(converter: Converter) -> i32;
        pub fn dxil_spv_converter_get_compiled_spirv(
            converter: Converter,
            compiled: *mut CompiledSpirv,
        ) -> i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library says which version it is; run it to prove the link works.
    #[test]
    fn the_library_is_there() {
        assert!(version().0 >= 2, "{:?}", version());
    }

    /// A real program of `render.pack`, when one is named:
    /// `TEQUILA_TEST_DXIL=/tmp/teq-v0/fails/x-3-0.dxil cargo test -p tequila-vk --features dxil`.
    #[test]
    #[ignore = "needs TEQUILA_TEST_DXIL: a program of render.pack"]
    fn converts_a_pack_program() {
        let path = std::env::var("TEQUILA_TEST_DXIL").expect("TEQUILA_TEST_DXIL");
        let container = std::fs::read(&path).expect("the container");
        assert_eq!(stage(&container).expect("a stage"), Stage::Compute);
        let words = to_spirv(&container, Roots::default()).expect("words");
        assert_eq!(words[0], 0x0723_0203, "SPIR-V magic");
    }
}
