use serde::Serialize;

use crate::cpu_profile::{self, AutoChoice, CpuInfo, Profile};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub display_width: Option<u32>,
    pub display_height: Option<u32>,
    pub estimated_vram_mib: Option<i64>,
    #[serde(skip)]
    pub(crate) vendor_id: Option<u32>,
    pub vram_bytes: Option<usize>,
    /// DXGI local-memory budget the OS grants this process (`QueryVideoMemoryInfo`).
    pub vram_budget_bytes: Option<u64>,
    pub ram_bytes: Option<u64>,
    pub logical_cores: usize,
    pub os: String,
    pub cpu: CpuInfo,
    pub cpu_auto: AutoChoice,
    pub cpu_profiles: Vec<Profile>,
}

// Adapted from VODKA 94ca6b8 (GPL-3.0-or-later). Match larp-ultrawide's
// physical primary screen size even when Windows display scaling is active.
#[cfg(windows)]
fn primary_display() -> Option<(u32, u32)> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    }
    // SAFETY: use the documented per-monitor V2 context and restore it on this thread.
    unsafe {
        let previous = SetThreadDpiAwarenessContext(-4);
        let (w, h) = (GetSystemMetrics(0), GetSystemMetrics(1));
        if previous != 0 {
            SetThreadDpiAwarenessContext(previous);
        }
        (w > 0 && h > 0).then_some((w as u32, h as u32))
    }
}

#[cfg(not(windows))]
fn primary_display() -> Option<(u32, u32)> {
    // Wayland: no portable query without a compositor protocol; the launcher's own
    // resolution list and console presets decide (a display size is only used for
    // Auto + Ultrawide).
    None
}

pub(crate) fn output_size(opt: &crate::LaunchOptions, display: Option<(u32, u32)>) -> String {
    if opt.resolution != crate::settings::DEFAULT {
        return opt.resolution.clone();
    }
    if let Some((w @ 640..=7680, h @ 360..=4320)) = display.filter(|_| opt.ultrawide) {
        return format!("{w}x{h}");
    }
    // Tequila leaves Auto unset on both consoles, without a preset clamp.
    if opt.console == "series-x" {
        "3840x2160"
    } else {
        "1920x1080"
    }
    .into()
}

fn finish(
    vendor_id: Option<u32>,
    gpu: Option<String>,
    vram_bytes: Option<usize>,
    vram_budget_bytes: Option<u64>,
    os: String,
) -> Hardware {
    let cpu = cpu_profile::detect();
    let ram = crate::config::host_ram();
    let display = primary_display();
    Hardware {
        display_width: display.map(|d| d.0),
        display_height: display.map(|d| d.1),
        vendor_id,
        estimated_vram_mib: None,
        gpu,
        vram_bytes,
        vram_budget_bytes,
        ram_bytes: (ram > 0).then_some(ram),
        logical_cores: cpu.logical_cores,
        os,
        cpu_auto: cpu_profile::auto_choice(&cpu),
        cpu_profiles: cpu_profile::profiles(&cpu),
        cpu,
    }
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3, IDXGIFactory1,
                IDXGIFactory6,
            },
            System::SystemInformation::OSVERSIONINFOW,
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // DXGI fills the adapter descriptor and ntdll fills the sized version structure.
    let adapter = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .and_then(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                (0..)
                    .map_while(|index| {
                        preferred
                            .as_ref()
                            .map_or_else(
                                || factory.EnumAdapters1(index),
                                |factory| {
                                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                        index,
                                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                    )
                                },
                            )
                            .ok()
                    })
                    .filter_map(|adapter| adapter.GetDesc1().ok().map(|desc| (adapter, desc)))
                    .find(|(_, desc)| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            })
    };
    let budget = adapter.as_ref().and_then(|(adapter, _)| {
        let adapter = adapter.cast::<IDXGIAdapter3>().ok()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: node 0 exists on every adapter; `info` is a writable out value.
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }
            .ok()?;
        (info.Budget > 0).then_some(info.Budget)
    });
    let adapter = adapter.map(|(_, desc)| desc);
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    finish(
        adapter.as_ref().map(|desc| desc.VendorId),
        adapter.as_ref().map(|desc| {
            String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_owned()
        }),
        adapter.map(|desc| desc.DedicatedVideoMemory),
        budget,
        os,
    )
}

/// Linux: what the proprietary NVIDIA driver says (`nvidia-smi`, else the kernel's
/// `/proc/driver/nvidia`), else the DRM vendor of the first card.
#[cfg(not(windows))]
mod linux_gpu {
    use std::path::PathBuf;
    use std::process::Command;

    pub(super) struct Gpu {
        pub name: String,
        pub vendor: u32,
        pub vram_bytes: Option<usize>,
        pub driver: Option<(u32, u32)>,
        pub count: usize,
    }

    /// `621.73.04` → `(621, 73)`.
    pub(super) fn version(text: &str) -> Option<(u32, u32)> {
        let mut parts = text.trim().split('.');
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    }

    pub(super) fn nvidia() -> Option<Gpu> {
        if let Ok(out) = Command::new("nvidia-smi")
            .args([
                "--query-gpu=name,memory.total,driver_version",
                "--format=csv,noheader,nounits",
            ])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let all: Vec<(String, usize, Option<(u32, u32)>)> = text
                .lines()
                .filter_map(|line| {
                    let mut parts = line.split(',').map(str::trim);
                    let name = parts.next()?.to_owned();
                    let memory = parts.next()?.parse::<f64>().ok()? * (1u64 << 20) as f64;
                    let driver = parts.next().and_then(version);
                    (!name.is_empty()).then(|| (name, memory as usize, driver))
                })
                .collect();
            let count = all.len();
            // The card with the most memory is the one the game should draw with (two NVIDIA
            // cards: the 5060 Ti over the 4070 here; Windows' HIGH_PERFORMANCE order does the same).
            if let Some((name, vram_bytes, driver)) =
                all.into_iter().max_by_key(|(_, vram, _)| *vram)
            {
                return Some(Gpu {
                    name,
                    vendor: 0x10de,
                    vram_bytes: Some(vram_bytes),
                    driver,
                    count,
                });
            }
        }
        // The kernel module's own record (older drivers, or nvidia-smi missing).
        let gpus = PathBuf::from("/proc/driver/nvidia/gpus");
        let mut names: Vec<String> = std::fs::read_dir(&gpus)
            .ok()?
            .flatten()
            .filter_map(|entry| std::fs::read_to_string(entry.path().join("information")).ok())
            .filter_map(|info| {
                info.lines()
                    .find_map(|l| l.trim().strip_prefix("Model:"))
                    .map(|m| m.trim().to_owned())
            })
            .collect();
        names.sort();
        let count = names.len();
        let name = names.pop()?;
        let driver = std::fs::read_to_string("/proc/driver/nvidia/version")
            .ok()
            .and_then(|v| v.split_whitespace().find_map(version));
        Some(Gpu {
            name,
            vendor: 0x10de,
            vram_bytes: None,
            driver,
            count,
        })
    }

    const AMD: u32 = 0x1002;
    const INTEL: u32 = 0x8086;

    /// The DRM cards under `/sys/class/drm` (AMD, Intel, or NVIDIA without a driver query).
    pub(super) fn drm() -> Option<Gpu> {
        let entries = std::fs::read_dir("/sys/class/drm").ok()?;
        let mut count = 0usize;
        let mut found: Option<Gpu> = None;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("card") || name.contains('-') {
                continue;
            }
            let device = entry.path().join("device");
            let vendor_text = std::fs::read_to_string(device.join("vendor")).unwrap_or_default();
            let vendor =
                u32::from_str_radix(vendor_text.trim().trim_start_matches("0x"), 16).unwrap_or(0);
            match vendor {
                0x10de | AMD | INTEL => {}
                _ => continue,
            }
            count += 1;
            let vram = |file: &str| -> Option<usize> {
                std::fs::read_to_string(device.join(file))
                    .ok()?
                    .trim()
                    .parse::<usize>()
                    .ok()
            };
            let vram_bytes = if vendor == AMD {
                vram(&"mem_info_vram_total")
            } else {
                None
            };
            let name = match vendor {
                0x10de => "NVIDIA GPU".to_owned(),
                AMD => "AMD GPU".to_owned(),
                _ => "Intel GPU".to_owned(),
            };
            if found.is_none()
                || vram_bytes.unwrap_or(0) > found.as_ref().and_then(|g| g.vram_bytes).unwrap_or(0)
            {
                found = Some(Gpu {
                    name,
                    vendor,
                    vram_bytes,
                    driver: None,
                    count: 0,
                });
            }
        }
        found.map(|mut gpu| {
            gpu.count = count;
            gpu
        })
    }

    pub(super) fn probe() -> Option<Gpu> {
        nvidia().or_else(drm)
    }

    /// `/etc/os-release`'s name and the kernel version.
    pub(super) fn os() -> String {
        let name = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|l| {
                    l.strip_prefix("PRETTY_NAME=")
                        .map(|v| v.trim_matches('"').to_owned())
                })
            })
            .unwrap_or_else(|| "Linux".into());
        match std::fs::read_to_string("/proc/sys/kernel/osrelease") {
            Ok(release) => format!("{name} · {}", release.trim()),
            Err(_) => name,
        }
    }
}

/// What the Setup tab reads on Linux: the same [`Facts`] the Windows DXGI path fills.
#[cfg(not(windows))]
pub(crate) fn linux_facts() -> (String, u32, f64, Option<(u32, u32)>, usize) {
    match linux_gpu::probe() {
        Some(gpu) => (
            gpu.name,
            gpu.vendor,
            gpu.vram_bytes.unwrap_or(0) as f64 / (1u64 << 30) as f64,
            gpu.driver,
            gpu.count,
        ),
        None => (String::new(), 0, 0.0, None, 0),
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    match linux_gpu::probe() {
        Some(gpu) => finish(
            Some(gpu.vendor),
            Some(gpu.name),
            gpu.vram_bytes,
            None,
            linux_gpu::os(),
        ),
        None => finish(None, None, None, None, linux_gpu::os()),
    }
}

#[test]
fn auto_ultrawide_budgets_native_pixels_and_preserves_explicit_modes() {
    use crate::{Config, budget, settings::Values};
    let mut hw = finish(Some(0x10de), None, Some(10 << 30), None, String::new());
    let mut cfg = Config::default();
    let values = Values::new();
    for (console, fallback) in [("series-s", "1920x1080"), ("series-x", "3840x2160")] {
        cfg.launch.console = console.into();
        for (w, h) in [(3840, 1600), (5120, 2160), (5120, 1440), (2560, 1080)] {
            hw.display_width = Some(w);
            hw.display_height = Some(h);
            let display = Some((w, h));
            cfg.launch.ultrawide = true;
            cfg.launch.resolution = crate::settings::DEFAULT.into();
            let auto = budget::estimate(&hw, &cfg, &values);
            let native = format!("{w}x{h}");
            assert_eq!(output_size(&cfg.launch, display), native);
            assert_eq!(output_size(&cfg.launch, None), fallback);
            assert_eq!(output_size(&cfg.launch, Some((7681, 2160))), fallback);
            cfg.launch.ultrawide = false;
            assert_eq!(output_size(&cfg.launch, display), fallback);
            cfg.launch.resolution = native;
            assert_eq!(auto, budget::estimate(&hw, &cfg, &values));
            cfg.launch.ultrawide = true;
            cfg.launch.resolution = "3440x1440".into();
            assert_eq!(output_size(&cfg.launch, display), "3440x1440");
            assert_ne!(auto, budget::estimate(&hw, &cfg, &values));
        }
    }
}
