#!/usr/bin/env bash
# Steam non-Steam shortcut entry point for TEQUILA.
# Mirrors the launcher's launch logic (process.rs prepare_command) so the game
# starts with the same env, wine, gamescope and GPU handling as the GUI launcher.
#
# Add this script to Steam as a non-Steam game:
#   Steam → Games → Add a Non-Steam Game → Browse → this file
#
# gpu-run frees the RTX 5060 Ti (model drops to 9B fallback on the 4070),
# runs the game, then restores llama-qwen36 when the game exits.
set -euo pipefail

GAME_DIR="/run/media/hernan/Data/scarlett-run"
# LARP_DATA_DIR must be the data ROOT (no title id): the game appends the title
# itself (<data_dir>/<title>/saves, system/mod.rs). Including /7952987A here made
# it look in data/7952987A/7952987A/saves (empty) instead of data/7952987A/saves
# where the VODKA saves live — so transferred saves never showed in the load menu.
# Matches the launcher default (config.rs: game_dir.join("data")) and run.sh.
DATA_DIR="$GAME_DIR/data"
CACHE_DIR="$HOME/.local/share/project-tuxbox/prefixes/GE-Proton11-15-x86_64/drive_c/users/steamuser/AppData/Local/larp/cache"
BINDINGS="$GAME_DIR/native/bindings.ini"
STREAMLINE_DIR="$GAME_DIR/streamline"
MFG_DLL="$GAME_DIR/mfg/MFGUnlocker.dll"

# --- wine prefix: tuxbox prefix (has g: -> game dir) or tequila default ---
WINEPREFIX="$HOME/.local/share/project-tuxbox/prefixes/GE-Proton11-15-x86_64"
[[ -d "$WINEPREFIX" ]] || WINEPREFIX="$HOME/.local/share/tequila/wineprefix"
mkdir -p "$WINEPREFIX"

# --- wine binary: GE-Proton11-15 (matches the prefix), else newest GE-Proton ---
WINE="$HOME/.local/share/Steam/compatibilitytools.d/GE-Proton11-15-x86_64/files/bin/wine"
if [[ ! -x "$WINE" ]]; then
    WINE=""
    for d in "$HOME/.local/share/Steam/compatibilitytools.d"/GE-Proton*/files/bin/wine; do
        [[ -x "$d" ]] && WINE="$d"
    done
fi
[[ -n "$WINE" ]] || { echo "tequila-steam: no GE-Proton wine found" >&2; exit 1; }

# --- gamescope wrapper (same as launcher platform/linux/mod.rs gamescope_args) ---
# Options end with `--`; wine is a positional arg after it (no --wine flag).
# --prefer-vk-device 10de:2d04 = RTX 5060 Ti (the card gpu-run frees for the game).
GAMESCOPE_ARGS=()
if command -v gamescope &>/dev/null; then
    GAMESCOPE_ARGS=(gamescope --backend wayland -W 2560 -w 2560 -H 1440 -h 1440 -f --prefer-vk-device 10de:2d04 --)
fi

# --- LARP_* env (mirrors process.rs prepare_command for this config) ---
export LARP_ENGINE=native
export LARP_LOG=info
export NO_COLOR=1
export LARP_GAME_DIR="$GAME_DIR"
export LARP_CACHE_DIR="$CACHE_DIR"
export LARP_DATA_DIR="$DATA_DIR"
export LARP_RESOLUTION=2560x1440
export LARP_MIP_BIAS=stable
export LARP_RT=1
export LARP_SUBRENDER_WORKERS=auto
export LARP_LAZY_PIPELINES=0
export LARP_PERF_OVERLAY=0
# Write the native program's log (fps / draws / pace / long frames) so a run can be
# diagnosed afterwards. The program derives tequila-native.log beside this file
# (apps/larp/src/native.rs log_beside) in the same logs folder it uses by default.
export LARP_LOG_FILE="$GAME_DIR/data/7952987A/logs/tequila.log"
# Cap pictures SHOWN, generated ones included (render/frames.rs caps::shown): with
# frame_generation = 2x on a 144 Hz screen the engine makes 72 real + 72 generated
# frames instead of up to 144 real ones + their doubles.
export LARP_FRAME_CAP=144
# F2 "what limits the frames" panel on from the start.
export LARP_WHAT_LIMITS_FPS=1
# Card clock per program/target in the every-300-frames report (render/clock.rs).
export LARP_PC_RENDER_TIMES=1
export LARP_QUAD_PREWARM=1
export LARP_WEATHER_FIX=1
export LARP_ACHIEVEMENTS=1
export LARP_DS_SPEAKER=1
export LARP_DS_TRIGGER_STRENGTH=strong
# LARP_STREAMLINE_DIR + LARP_MFG_UNLOCKER (streamline dir exists, MFG dll exists)
[[ -f "$STREAMLINE_DIR/sl.common.dll" ]] && export LARP_STREAMLINE_DIR="$STREAMLINE_DIR"
[[ -f "$MFG_DLL" ]] && export LARP_MFG_UNLOCKER="$MFG_DLL"
# LARP_MNK_BINDINGS
[[ -f "$BINDINGS" ]] && export LARP_MNK_BINDINGS="$BINDINGS"
# LARP_OVERLAY_THEME (sunset preset, same palette as overlay_theme_env)
export LARP_OVERLAY_THEME="sunset;bg=#07142b;bg-elevated=#0b1d3d;surface=#112954;surface-hover=#17376e;border=#1e3e78;border-strong=#3968b8;fg=#f3f7ff;fg-muted=#a9c2e8;fg-subtle=#6d8cc0;accent=#ff74be;accent-fg=#07142b;ok=#5eead4;warn=#fbbf24;danger=#fb7185"

# --- wine env (mirrors platform/linux/mod.rs wrap()) ---
export WINEPREFIX
PROTON_DIR="$(dirname "$(dirname "$WINE")")"  # .../files
export WINEDLLPATH="$PROTON_DIR/lib/wine"
export PROTONPATH="$PROTON_DIR"
export GAMEID="umu-2804560"
export WINEDLLOVERRIDES="d3d12,d3d12core,dxgi=n,b"
export DXVK_CONFIG="dxgi.hideNvidiaGpu = False; dxgi.hideAmdGpu = False"
export LARP_CVV=1
# Resizable BAR is on in BIOS now; Windows GPU_UPLOAD heaps are used
# ("uses Windows GPU_UPLOAD" in the log). The old no-ReBAR fallback (ordinary memory
# the card reads over PCIe) is only for a card that reports no in-place heap.
export LARP_PC_RENDER_SHARED=0

# --- cleanup: keep Steam's "Stop" button from sticking ---
# When the game exits (especially via crash/abort, e.g. exit 134 on quit), wine
# service processes (winedevice.exe) and the gamescope reaper wrapper can survive.
# They stay inside Steam's launch process tree, so Steam keeps showing "Stop"
# until they die (seen 2026-12-26; SIGTERM is ignored, needs SIGKILL).
cleanup() {
    # 1. ask wineserver to kill every wine process for this prefix
    [[ -x "$PROTON_DIR/files/bin/wineserver" ]] && "$PROTON_DIR/files/bin/wineserver" -k 2>/dev/null
    # 2. sweep orphans wineserver -k can't reach (its wineserver already died):
    #    wine processes whose env still points at this prefix
    local p pid exe
    for p in /proc/[0-9]*; do
        pid=${p#/proc/}
        [[ $pid == $$ || $pid == "$PPID" ]] && continue
        exe=$(readlink "$p/exe" 2>/dev/null) || continue
        case $exe in
            *winedevice*|*wineserver*|*wine-preloader*|*/bin/wine)
                if tr '\0' '\n' < "$p/environ" 2>/dev/null | grep -qxF "WINEPREFIX=$WINEPREFIX"; then
                    kill -9 "$pid" 2>/dev/null
                fi
                ;;
        esac
    done
    # 3. the gamescope reaper wrapper has been seen to outlive its wine child
    pkill -9 -f "gamescopereaper.*tequila\.exe" 2>/dev/null
    return 0
}
trap cleanup EXIT

# --- launch ---
status=0
gpu-run -- "${GAMESCOPE_ARGS[@]}" "$WINE" "$GAME_DIR/tequila.exe" \
    run 'G:\game_scarlett_master.exe' --execute --console series-x -- -skipToIIS || status=$?
exit "$status"
