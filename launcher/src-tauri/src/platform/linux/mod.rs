//! Linux host: where Wine (Proton), the prefix and gamescope are, and how a command
//! meant for `tequila.exe` becomes one Wine can run.
//!
//! On Windows the launcher starts `tequila.exe` directly. On Linux `tequila.exe` is a
//! Windows program: it runs under a Wine/Proton build with the prefix's `g:` drive
//! mapped to the game's folder, `vkd3d-proton` and DXVK doing Direct3D 12, and (for the
//! native renderer) the environment found in `docs/linux-port-plan.md`, Phase 2.
//!
//! Everything here can be named explicitly; without an env the first reasonable one is
//! taken:
//!
//! | env | what | default |
//! |---|---|---|
//! | `TEQUILA_WINE` | the `wine` binary | `<proton>/files/bin/wine`, newest `GE-Proton*`, `wine` in PATH |
//! | `TEQUILA_PROTON` | the Proton folder (`files/lib/wine` builtins) | the Proton the wine binary belongs to |
//! | `TEQUILA_WINEPREFIX` | the prefix | `$XDG_DATA_HOME/tequila/wineprefix` |
//! | `TEQUILA_GAMESCOPE` | gamescope binary; `0` turns it off | `gamescope` in PATH |
//! | `TEQUILA_VK_DEVICE` | `--prefer-vk-device` (PCI id, e.g. `10de:2d04`) | none |
//! | `TEQUILA_GAMESCOPE_SIZE` | `-w`/`-h` of the gamescope window | `1920x1080` |
//! | `TEQUILA_DLL_OVERRIDES` | `WINEDLLOVERRIDES` | `d3d12,d3d12core,dxgi=n,b` |
//! | `TEQUILA_DXVK_CONFIG` | `DXVK_CONFIG` | `dxgi.hideNvidiaGpu = False; dxgi.hideAmdGpu = False` |

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

/// A Wine/Proton runner: the binary to start, where its builtin DLLs are and the prefix.
#[derive(Clone, Debug)]
pub(crate) struct Runner {
    pub wine: PathBuf,
    pub proton: Option<PathBuf>,
    pub prefix: PathBuf,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn home() -> Option<PathBuf> {
    env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

fn data_home() -> Option<PathBuf> {
    env_path("XDG_DATA_HOME").or_else(|| home().map(|h| h.join(".local/share")))
}

/// Whether there is anything for Wine to run.
pub(crate) fn available() -> bool {
    runner().is_some()
}

/// The Proton folder a wine binary belongs to (`<proton>/files/bin/wine` → `<proton>`).
fn proton_of(wine: &Path) -> Option<PathBuf> {
    let bin = wine.parent()?;
    let files = bin.parent()?;
    let proton = files.parent()?;
    (files.file_name()? == "files" && bin.file_name()? == "bin").then(|| proton.to_owned())
}

/// Newest `GE-Proton*` (or `Proton*`) under the usual Steam compatibilitytools folders.
fn found_proton() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(h) = home() {
        roots.push(h.join(".local/share/Steam/compatibilitytools.d"));
    }
    if let Some(h) = env_path("STEAM_COMPAT_DIR") {
        roots.push(h);
    }
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("GE-Proton") || name.starts_with("Proton")) {
                continue;
            }
            let wine = dir.join("files/bin/wine");
            if !wine.is_file() {
                continue;
            }
            // The newest folder wins (mtime of `files/bin/wine`).
            let when = std::fs::metadata(&wine)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(at, _)| when > *at) {
                best = Some((when, dir));
            }
        }
    }
    best.map(|(_, dir)| dir)
}

fn wine_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let path = path.to_string_lossy().into_owned();
    path.split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.is_file())
}

/// `TEQUILA_WINE` > `<TEQUILA_PROTON>/files/bin/wine` > newest GE-Proton > `wine` in PATH.
pub(crate) fn runner() -> Option<Runner> {
    let wine = env_path("TEQUILA_WINE")
        .or_else(|| {
            env_path("TEQUILA_PROTON")
                .map(|p| p.join("files/bin/wine"))
                .filter(|p| p.is_file())
        })
        .or_else(|| found_proton().map(|p| p.join("files/bin/wine")))
        .or_else(|| wine_in_path("wine"))
        .or_else(|| wine_in_path("wine64"))?;
    let proton = env_path("TEQUILA_PROTON")
        .filter(|p| p.is_dir())
        .or_else(|| proton_of(&wine).filter(|p| p.is_dir()));
    let prefix = env_path("TEQUILA_WINEPREFIX")
        .or_else(|| data_home().map(|d| d.join("tequila/wineprefix")))
        .unwrap_or_else(|| PathBuf::from(".tequila-wineprefix"));
    Some(Runner {
        wine,
        proton,
        prefix,
    })
}

fn gamescope_binary() -> Option<PathBuf> {
    match std::env::var_os("TEQUILA_GAMESCOPE") {
        Some(v) if v == "0" || v.eq_ignore_ascii_case("off") => None,
        Some(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => wine_in_path("gamescope"),
    }
}

/// Whether gamescope is there to be used (the Wayland presentation shim for NVIDIA).
pub(crate) fn gamescope_available() -> bool {
    gamescope_binary().is_some()
}

/// The gamescope options before the `--` (the NVIDIA Wayland swapchain needs its shim).
fn gamescope_args() -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let backend = env_path("WAYLAND_DISPLAY").map(|_| "wayland");
    match backend {
        Some(b) => args.extend(["--backend".into(), b.into()]),
        None => args.extend(["--backend".into(), "x11".into()]),
    }
    if let Some(device) = env_path("TEQUILA_VK_DEVICE") {
        args.push("--prefer-vk-device".into());
        args.push(device.into_os_string());
    }
    let size = std::env::var("TEQUILA_GAMESCOPE_SIZE").unwrap_or_else(|_| "1920x1080".into());
    if let Some((w, h)) = size.split_once('x') {
        // The gamescope output and its nested window at the size, fullscreen on the host output.
        for flag in ["-W", "-w"] {
            args.push(flag.into());
            args.push(w.into());
        }
        for flag in ["-H", "-h"] {
            args.push(flag.into());
            args.push(h.into());
        }
        args.push("-f".into());
    }
    args.push("--".into());
    args
}

/// The `g:`-style drive of `prefix` that holds `path`, if any: (`G`, the rest under it).
fn drive_of(prefix: &Path, path: &Path) -> Option<(String, PathBuf)> {
    let dosdevices = prefix.join("dosdevices");
    let mut best: Option<(usize, String, PathBuf)> = None;
    for entry in std::fs::read_dir(&dosdevices).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // `c:` .. `z:` (or a `g:` symlink to the folder); skip `com1`, `prn`, `lpt1`...
        let Some(letter) = name.strip_suffix(':') else {
            continue;
        };
        if letter.len() != 1
            || !letter
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        let target = if target.is_absolute() {
            target
        } else {
            dosdevices.join(target)
        };
        let target = std::fs::canonicalize(&target).unwrap_or(target);
        let Ok(rest) = path.strip_prefix(&target) else {
            continue;
        };
        let score = target.components().count();
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, letter.to_ascii_uppercase(), rest.to_owned()));
        }
    }
    best.map(|(_, letter, rest)| (letter, rest))
}

fn backslashed(rest: &Path) -> String {
    rest.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\\")
}

/// A unix path as the Windows program sees it: the prefix's drive that holds it (`G:\…`),
/// else `Z:\…` (Wine's own drive for `/`).
pub(crate) fn to_wine_path_in(prefix: &Path, path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let (letter, rest) = drive_of(prefix, &canonical).unwrap_or_else(|| {
        // Nothing maps here: Wine always mounts `/` as `Z:`.
        let rest = canonical.strip_prefix("/").unwrap_or(&canonical).to_owned();
        ("Z".to_owned(), rest)
    });
    let tail = backslashed(&rest);
    if tail.is_empty() {
        format!("{letter}:\\")
    } else if canonical.is_dir() && !tail.ends_with('\\') {
        // A directory keeps its trailing backslash, as `G:\` is written elsewhere.
        format!("{letter}:\\{tail}\\")
    } else {
        format!("{letter}:\\{tail}")
    }
}

/// Looks like a unix absolute path (not a Windows one, not a name).
fn is_unix_path(text: &str) -> bool {
    text.starts_with('/') && !text.starts_with("//") && !text.contains('\0')
}

/// Turns one env value into what the Windows program should see.
fn env_value(prefix: &Path, value: &OsStr) -> OsString {
    let text = value.to_string_lossy();
    if is_unix_path(&text) {
        to_wine_path_in(prefix, Path::new(text.as_ref())).into()
    } else {
        value.to_owned()
    }
}

/// Wraps a command built for `tequila.exe` into one Wine (and gamescope) can run:
/// the program and its unix-path arguments and `LARP_*_DIR` values become Windows paths of
/// the prefix's drives, and the environment the native renderer needs is added.
pub(crate) fn wrap(child: Command, runner: &Runner) -> Result<Command> {
    let prefix = &runner.prefix;
    let program = child.get_program().to_os_string();
    let program = Path::new(program.as_os_str());
    if !program.is_file() {
        bail!(
            "{} is not there (set the Tequila executable in Settings → Game & Paths)",
            program.display()
        );
    }
    // The program itself goes to wine as a unix path; wine maps it (usually through `Z:`).
    let mut out = match gamescope_binary() {
        Some(gamescope) => {
            let mut c = Command::new(gamescope);
            c.args(gamescope_args());
            c.arg(&runner.wine);
            c
        }
        None => Command::new(&runner.wine),
    };
    out.arg(program);
    for arg in child.get_args() {
        let text = arg.to_string_lossy();
        if is_unix_path(&text) && Path::new(text.as_ref()).exists() {
            out.arg(to_wine_path_in(prefix, Path::new(text.as_ref())));
        } else {
            out.arg(arg);
        }
    }
    if let Some(dir) = child.get_current_dir() {
        // The launcher's folders are the prefix's drives; the working directory stays the
        // unix one (wine takes it as it is).
        out.current_dir(dir);
    }
    // What `prepare_command` set (and cleared) for the Windows program.
    for (key, value) in child.get_envs() {
        match value {
            Some(value) => {
                out.env(key, env_value(prefix, value));
            }
            None => {
                out.env_remove(key);
            }
        }
    }
    // Wine and the renderer's environment (docs/linux-port-plan.md, Phase 2 result).
    let protondir = runner.proton.as_ref().map(|p| p.join("files/lib/wine"));
    out.env("WINEPREFIX", prefix);
    if let Some(dir) = &protondir {
        out.env("WINEDLLPATH", dir);
        out.env("PROTONPATH", runner.proton.as_ref().expect("proton dir"));
    }
    out.env(
        "GAMEID",
        std::env::var("GAMEID").unwrap_or_else(|_| "umu-2804560".into()),
    );
    out.env(
        "WINEDLLOVERRIDES",
        std::env::var("TEQUILA_DLL_OVERRIDES")
            .unwrap_or_else(|_| "d3d12,d3d12core,dxgi=n,b".into()),
    );
    out.env(
        "DXVK_CONFIG",
        std::env::var("TEQUILA_DXVK_CONFIG")
            .unwrap_or_else(|_| "dxgi.hideNvidiaGpu = False; dxgi.hideAmdGpu = False".into()),
    );
    // The card gate of the native route under vkd3d (no NVAPI, no Resizable BAR).
    out.env("LARP_CVV", "1");
    out.env("LARP_PC_RENDER_SHARED", "1");
    for key in ["VKD3D_FILTER_DEVICE_NAME", "DXVK_FILTER_DEVICE_NAME"] {
        if let Ok(v) = std::env::var(key) {
            out.env(key, v);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tequila-linux-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mapped_prefix(root: &Path) -> PathBuf {
        let prefix = root.join("prefix");
        let dosdevices = prefix.join("dosdevices");
        std::fs::create_dir_all(&dosdevices).unwrap();
        let g = root.join("games");
        std::fs::create_dir_all(&g).unwrap();
        std::os::unix::fs::symlink(&g, dosdevices.join("g:")).unwrap();
        std::fs::create_dir_all(prefix.join("drive_c")).unwrap();
        std::os::unix::fs::symlink(prefix.join("drive_c"), dosdevices.join("c:")).unwrap();
        std::os::unix::fs::symlink("/", dosdevices.join("z:")).unwrap();
        g
    }

    #[test]
    fn a_folder_under_g_is_written_on_g() {
        let root = scratch("map");
        let games = mapped_prefix(&root);
        let prefix = root.join("prefix");
        let exe = games.join("scarlett-run/game_scarlett_master.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"x").unwrap();
        assert_eq!(
            to_wine_path_in(&prefix, &exe),
            r"G:\scarlett-run\game_scarlett_master.exe"
        );
        // The game's folder itself.
        assert_eq!(to_wine_path_in(&prefix, &games), r"G:\");
        // The prefix's own drive_c is C:, not Z:.
        assert_eq!(to_wine_path_in(&prefix, &prefix.join("drive_c")), r"C:\");
        // Anything else is under Z:.
        assert_eq!(
            to_wine_path_in(&prefix, Path::new("/etc/hostname")),
            r"Z:\etc\hostname"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn env_values_that_are_unix_paths_become_windows_ones() {
        let root = scratch("env");
        let games = mapped_prefix(&root);
        let prefix = root.join("prefix");
        assert_eq!(
            env_value(&prefix, games.as_os_str()),
            OsString::from(r"G:\")
        );
        assert_eq!(
            env_value(&prefix, OsStr::new("native")),
            OsString::from("native")
        );
        assert_eq!(env_value(&prefix, OsStr::new("1")), OsString::from("1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wrap_runs_wine_on_the_program_and_keeps_its_arguments() {
        let root = scratch("wrap");
        let games = mapped_prefix(&root);
        let prefix = root.join("prefix");
        let tequila = games.join("tequila.exe");
        std::fs::write(&tequila, b"x").unwrap();
        let game = games.join("game_scarlett_master.exe");
        std::fs::write(&game, b"x").unwrap();
        let runner = Runner {
            wine: PathBuf::from("/usr/bin/wine"),
            proton: None,
            prefix: prefix.clone(),
        };

        let mut child = Command::new(&tequila);
        child
            .arg("run")
            .arg(&game)
            .arg("--execute")
            .env("LARP_GAME_DIR", &games)
            .env("LARP_CACHE_DIR", &games.join("cache"))
            .env("LARP_ENGINE", "native")
            .env_remove("LARP_LOG_FILE");
        let tequila_text = tequila.to_string_lossy().into_owned();
        let wrapped = wrap(child, &runner).unwrap();
        let args: Vec<String> = wrapped
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // gamescope may be in PATH on this machine: the wine part is what is checked.
        let at = args.iter().position(|a| a == "/usr/bin/wine").unwrap_or(0);
        let after = &args[at..];
        assert_eq!(after[0], "/usr/bin/wine");
        assert_eq!(after[1], tequila_text);
        assert_eq!(after[2], "run");
        assert_eq!(after[3], r"G:\game_scarlett_master.exe");
        assert_eq!(after[4], "--execute");
        let envs: Vec<(String, Option<OsString>)> = wrapped
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_os_string()),
                )
            })
            .collect();
        let get = |name: &str| {
            envs.iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .flatten()
        };
        assert_eq!(get("LARP_GAME_DIR"), Some(OsString::from(r"G:\")));
        assert_eq!(get("LARP_CACHE_DIR"), Some(OsString::from(r"G:\cache")));
        assert_eq!(get("LARP_ENGINE"), Some(OsString::from("native")));
        assert_eq!(get("LARP_CVV"), Some(OsString::from("1")));
        assert_eq!(get("WINEPREFIX"), Some(prefix.as_os_str().to_owned()));
        assert!(
            envs.iter()
                .any(|(k, v)| k == "LARP_LOG_FILE" && v.is_none())
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
