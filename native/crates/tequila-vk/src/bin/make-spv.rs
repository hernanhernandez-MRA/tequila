//! Converts one DXIL container to SPIR-V, the way the renderer will at pipeline creation.
//!
//!     TEQUILA_DXIL_SPIRV_DIR=~/scratch/dxil-spirv/build \
//!         cargo run -p tequila-vk --features dxil --bin make-spv -- program.dxil out.spv
//!
//! Prints the translator's version, the stage, the word count, and the file's size. Root constants and
//! root descriptors are taken from `--roots <words>,<descriptors>` when the program's plan needs them.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: make-spv <input.dxil> <output.spv> [--roots words,descriptors]");
        return ExitCode::FAILURE;
    }
    let mut roots = tequila_vk::dxil::Roots::default();
    if let Some(at) = args.iter().position(|arg| arg == "--roots")
        && let Some(spec) = args.get(at + 1)
    {
        let (words, descriptors) = spec
            .split_once(',')
            .and_then(|(words, descriptors)| Some((words.parse().ok()?, descriptors.parse().ok()?)))
            .unwrap_or((0, 0));
        roots = tequila_vk::dxil::Roots {
            constant_words: words,
            descriptors,
        };
    }
    let container = match std::fs::read(&args[0]) {
        Ok(container) => container,
        Err(err) => {
            eprintln!("{}: {err}", args[0]);
            return ExitCode::FAILURE;
        }
    };
    let (major, minor, patch) = tequila_vk::dxil::version();
    println!("dxil-spirv {major}.{minor}.{patch}");
    match tequila_vk::dxil::stage(&container) {
        Ok(stage) => println!("stage {stage:?}"),
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    }
    match tequila_vk::dxil::to_spirv(&container, roots) {
        Ok(words) => {
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            if let Err(err) = std::fs::write(&args[1], &bytes) {
                eprintln!("{}: {err}", args[1]);
                return ExitCode::FAILURE;
            }
            println!(
                "{} words, {} bytes -> {}",
                words.len(),
                bytes.len(),
                args[1]
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
