//! `tuxbox-cache <render.pack> <requests-dir> <out-cache-dir>`: seeds TuxBox's
//! portable-shader cache from a `render.pack`, so the native port can draw the
//! game's picture without the host translating every console program again.
//!
//! TuxBox keys its portable cache by the SHA-256 of the shader bytes the runtime
//! hands it, and reads `<cache>/by_source/<sha256>.cso`. The recorded requests
//! (`<cache>/projectscarlett/<build>/requests/<sha256>.dxbc`) are those exact
//! bytes, so each file's name is already the key. A request whose BLAKE3 — the
//! pack's program id, the first eight bytes of its container's BLAKE3 — is a
//! program in the pack is seeded with that program's translation; the rest are
//! left for the host to compile. Rooted requests (those carrying an `RTS0`
//! chunk) are console containers with a root signature bound and are not bare
//! pack programs, so they are counted and skipped.
//!
//! The pack's code is a full portable DXBC container (magic `DXBC`, an LLVM
//! bitcode `DXIL` chunk), which is exactly what TuxBox's `read_portable_file`
//! accepts, so a seeded file is a cache hit with no further work.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The pack's magic, header size and row size: larp-pack's own, kept in step
/// here so this tool reads a pack without larp-pack exposing its internals.
const TAG: &[u8; 8] = b"HUSTLER2";
const HEAD: usize = 16;
const ENTRY: usize = 56;

/// Where a program's code lies in the pack: the row's `at` offset, the length
/// of the bindings that precede the code, and the code's own length.
#[derive(Clone, Copy)]
struct Spot {
    at: u64,
    bindings: u32,
    len: u32,
}

/// Every usual-form program of the pack, by its BLAKE3. A hash seen twice keeps
/// the first row, as the pack's own reader does.
fn pack_programs(path: &Path) -> std::io::Result<HashMap<u64, Spot>> {
    let mut file = std::fs::File::open(path)?;
    let mut head = [0u8; HEAD];
    file.read_exact(&mut head)?;
    if &head[..8] != TAG {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a render.pack: no HUSTLER2 head",
        ));
    }
    let count = u32::from_le_bytes(head[8..12].try_into().expect("four bytes")) as usize;
    let mut rows = vec![0u8; ENTRY * count];
    file.read_exact(&mut rows)?;
    let mut map = HashMap::with_capacity(count);
    for row in rows.chunks_exact(ENTRY) {
        // hash[0..8] stage[8] form[9] code_len[12..16] at[16..24] mark[24..48] bindings[48..52]
        if row[9] != 0 {
            continue; // only the usual form is a whole container's translation
        }
        let hash = u64::from_le_bytes(row[0..8].try_into().expect("eight bytes"));
        let len = u32::from_le_bytes(row[12..16].try_into().expect("four bytes"));
        let at = u64::from_le_bytes(row[16..24].try_into().expect("eight bytes"));
        let bindings = u32::from_le_bytes(row[48..52].try_into().expect("four bytes"));
        map.entry(hash).or_insert(Spot { at, bindings, len });
    }
    Ok(map)
}

/// Whether a DXBC container carries an `RTS0` chunk: a rooted request, whose
/// bytes are a console program with a root signature bound rather than the bare
/// container the pack translates.
fn rooted(data: &[u8]) -> bool {
    if data.len() < 32 || &data[..4] != b"DXBC" {
        return false;
    }
    let chunks = u32::from_le_bytes(data[28..32].try_into().expect("four bytes")) as usize;
    (0..chunks).any(|i| {
        let at = 32 + i * 4;
        if at + 4 > data.len() {
            return false;
        }
        let start = u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes")) as usize;
        start + 4 <= data.len() && &data[start..start + 4] == b"RTS0"
    })
}

/// Whether `s` is a SHA-256 in lower-case hex, the shape of a cache key.
fn is_key(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (Some(pack), Some(requests), Some(out)) = (args.next(), args.next(), args.next()) else {
        return Err("tuxbox-cache <render.pack> <requests-dir> <out-cache-dir>".to_owned());
    };
    let pack = PathBuf::from(&pack);
    let requests = PathBuf::from(&requests);
    let out = PathBuf::from(&out);

    let programs = pack_programs(&pack).map_err(|why| format!("{}: {why}", pack.display()))?;
    let entries =
        std::fs::read_dir(&requests).map_err(|why| format!("{}: {why}", requests.display()))?;
    let by_source = out.join("by_source");
    std::fs::create_dir_all(&by_source).map_err(|why| format!("{}: {why}", by_source.display()))?;

    let mut seeded = 0u64;
    let mut miss = 0u64;
    let mut rooted_count = 0u64;
    let mut links = 0u64;
    let mut bad_key = 0u64;
    let mut miss_samples: Vec<String> = Vec::new();
    let mut seen = 0u64;

    for entry in entries {
        let entry = entry.map_err(|why| why.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name.ends_with(".link") {
                links += 1;
            }
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("dxbc") {
            continue;
        }
        seen += 1;
        let key = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        if !is_key(&key) {
            bad_key += 1;
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|why| format!("{}: {why}", path.display()))?;
        if rooted(&bytes) {
            rooted_count += 1;
            continue;
        }
        let hash = larp_pack::hash(&bytes);
        let Some(spot) = programs.get(&hash) else {
            miss += 1;
            if miss_samples.len() < 12 {
                miss_samples.push(format!("{key} stage?"));
            }
            continue;
        };
        let mut file =
            std::fs::File::open(&pack).map_err(|why| format!("{}: {why}", pack.display()))?;
        file.seek(SeekFrom::Start(spot.at + u64::from(spot.bindings)))
            .map_err(|why| why.to_string())?;
        let mut code = vec![0u8; spot.len as usize];
        file.read_exact(&mut code)
            .map_err(|why| format!("{}: {why}", pack.display()))?;
        let dest = by_source.join(format!("{key}.cso"));
        std::fs::File::create(&dest)
            .and_then(|mut f| f.write_all(&code))
            .map_err(|why| format!("{}: {why}", dest.display()))?;
        seeded += 1;
    }

    println!("pack programs (usual form): {}", programs.len());
    println!("requests seen:              {seen}");
    println!("  seeded from the pack:     {seeded}");
    println!("  no pack program:          {miss}");
    println!("  rooted (RTS0, skipped):   {rooted_count}");
    println!("  bad key (skipped):        {bad_key}");
    println!("  .link pairs (skipped):    {links}");
    if !miss_samples.is_empty() {
        println!("sample misses:");
        for s in &miss_samples {
            println!("  {s}");
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("tuxbox-cache: {why}");
            std::process::ExitCode::FAILURE
        }
    }
}
