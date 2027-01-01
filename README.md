# librequake-rs — GPU-Offloaded Cross-Platform Quake in Rust

<p align="center">
  <img src="assets/icons/librequake-rs.png" alt="librequake-rs icon" width="160" height="160" />
</p>

A memory-safe, cross-platform **Quake** runtime in **Rust** (`wgpu`, `winit`, `gilrs`, `cpal`, `lewton`) built against [`GAME_SPEC.md`](GAME_SPEC.md) with a built-in **multi-pack Choose Map browser** covering **4 map packs (93+ playable maps)** on top of **LibreQuake `v0.10-beta`** open base assets:

| Tab | Pack | Maps | Colored `.lit` | Archive Path |
| :--- | :--- | :---: | :---: | :--- |
| **`MIRRORED`** | **Quake Mirrored v1.1** *(default)* | `38` | — | `assets/quake_mirrored/quake_mirrored_v1.1.zip` |
| **`RETROJAM 3`** | **MC Quake Retrojam 3** | `16` | `5` | `assets/mc_retrojam3/mc_retrojam3.zip` |
| **`30TH JAM`** | **MC Quake 30th Anniversary Jam** | `30` | `28` | `assets/mc_q30th_jam/mc_q30th_jam.zip` |
| **`LIBREQUAKE`** | **LibreQuake Base Campaign** | `9+` | Yes | `assets/librequake/` |

---

## Downloads & Releases

Prebuilt cross-platform packages are published automatically on the **[GitHub Releases page](https://github.com/felipezbofh/Quake_Rust/releases)** (`SHA256SUMS.txt` included):

| Platform | Available Packages |
| :--- | :--- |
| **Windows (`x86_64`)** | `.exe` installer (Inno Setup) · `.msi` installer (WiX) |
| **Linux (`x86_64`)** | `.flatpak` · `.rpm` · `.deb` · `.tar.gz` |
| **Raspberry Pi OS (`arm64`)** | `.deb` · `.tar.gz` |
| **macOS (`arm64` Apple Silicon)** | `.dmg` · `.zip` |

> **Note:** Every release package bundles **LibreQuake `v0.10-beta`** open base assets (`pak0.pak`, `pak1.pak`, looping Ogg Vorbis music, and license notices) for **instant offline play** — no first-run download is required. Optional community map packs (**Quake Mirrored v1.1**, **MC Quake Retrojam 3**, **MC Quake 30th Jam**) are not bundled and can be downloaded on demand via **`DOWNLOAD MAP PACKS`** in the Title Menu, `--fetch-assets`, or the included `fetch_assets` scripts (see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).

### macOS Gatekeeper / Quarantine Note

If a release build is not signed with an Apple Developer ID certificate, macOS Gatekeeper may show *"cannot be opened because Apple cannot check it for malicious software"*. Clear the quarantine attribute after installing:

```bash
# After dragging librequake-rs.app to /Applications (or unzipping):
xattr -dr com.apple.quarantine "/Applications/librequake-rs.app"

# If macOS blocks opening the .dmg itself:
xattr -dr com.apple.quarantine ~/Downloads/librequake-rs-*.dmg
```

---

## Screenshots

All screenshots below are real `1280×720` GPU frames captured directly via `librequake-rs --screenshot` / `--agent-play` on **Apple M5 (Metal)** using **LibreQuake `v0.10-beta`** open base assets and **Quake Mirrored v1.1** (`quake_mirrored_v1.1.zip`).

### Multi-Pack Choose Map Browser (`[M]` Anytime or `--map-select`)
![Multi-pack Choose Map browser showing Quake Mirrored v1.1](docs/screenshots/map_select_menu.png)

### MC Quake Retrojam 3 (`mc_rj3_caffeinefreak` · `15,663` Faces, `LIT: YES`)
![MC Retrojam 3 canyon waterfall map](docs/screenshots/retrojam3_caffeinefreak.png)

### Attract Mode (Real-Gameplay AI Combat — Mirrored `e1m2` Castle of the Damned, `NORMAL`)
![Arcade Attract Mode AI engaging grunt and ogre on mirrored e1m2 drawbridge](docs/screenshots/attract_mirrored_e1m2.png)

### Attract Mode (Real-Gameplay AI Combat — Mirrored `e2m1` The Installation, `NIGHTMARE`)
![Arcade Attract Mode AI engaging enforcer in mirrored e2m1 techbase](docs/screenshots/attract_mirrored_e2m1.png)

### Title Screen Menu (Live Panning Mirrored `start.bsp`, `HARD` Selected, `38 MAPS`)
![Title screen over live panning mirrored start hub with difficulty selector](docs/screenshots/mirrored_title_screen.png)

### Mirrored Start Hub (`start.bsp` · `6,170` Faces, Pure Mirrored Lightmaps)
![Mirrored start hub vaulted hall with EASY slipgate and torches](docs/agent_verify/02_hub_start_bsp.png)

### Mirrored Slipgate Complex (`e1m1` · `5,579` Faces, `508.7 FPS`)
![Mirrored e1m1 Slipgate Complex corridor](docs/screenshots/mirrored_e1m1.png)

### Player Death Animation & Overlay (Mirrored `e1m2`)
![Player death screen with tilted collapsed camera, red blood vignette, and YOU DIED overlay](docs/agent_verify/05_player_death.png)

---

## Measured Benchmarks (Apple M5 · Metal)

Captured via the built-in deterministic `--benchmark 216` harness (`1280×720`, `classic-plus` preset, full GPU readback included):

| Map | Source Pack | Faces | Effective Sim TPS | Render FPS | Avg Frame | p99 Frame | State Hash |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **`e1m1`** | Quake Mirrored v1.1 | `5,579` | `487.6 TPS` | **508.7 FPS** | `1.97 ms` | `5.91 ms` | `07BF61DA057DC008` |
| **`e1m2`** | Quake Mirrored v1.1 | `5,975` | `436.8 TPS` | **473.8 FPS** | `2.11 ms` | `9.23 ms` | `5EB078EC9E89E0E1` |

### Pack Integrity Verification (`--verify-pack`)
```text
=== Quake Mirrored v1.1 Pack Integrity Verification ===
ZIP SHA-256:       c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5  [OK]
QuakeC VM:         2153 functions, worldspawn ran 280 ops  [OK]
BSP29 Maps:        38 parsed  [OK]
```

### Autonomous Agent Playthrough (`--agent-play`)
```text
=== librequake-rs Agent Verification Report ===
Attract Mode OK:   true (dist=269.3 units, kills=2)
Title Screen OK:   true
Ghost Spawns:      0
Hub Distance:      313.1 units
Jam Map Tested:    e1m2
Jam Distance:      543.4 units
Difficulty Mobs:   E=16 / N=24 / H=42 / NM=42
Shots Fired:       3 (ammo used: 3)
Kills:             0
Avg Render Time:   3.05 ms (327.5 FPS)
Final State Hash:  4C260383C7071BDD
```

### Test Suite (`cargo test --workspace`)
All **27/27** unit and integration tests pass:
- `lq-app`: `icon::tests::embedded_app_icon_decodes_cleanly`, `packs::tests::discovers_installed_map_packs`, `downloader::tests::has_librequake_assets_detects_standard_layouts`, `downloader::tests::resolve_asset_paths_handles_explicit_and_default`, `downloader::tests::needs_download_is_false_when_bundled_librequake_present`, `downloader::tests::extract_zip_safely_skips_traversal_and_extracts_files`
- `lq-bsp`: `parses_all_38_quake_mirrored_bsp29_maps`, `parses_all_16_mc_retrojam3_maps`, `parses_all_30_mc_q30th_jam_bsp2_and_lit_maps`
- `lq-qc`: `verifies_and_loads_mc_q30th_progs_dat`
- `lq-sim`: `difficulty_spawnflags_and_scaling`, `real_maps_block_walking_through_walls`, `quake_mirrored_maps_collision_and_grounding`, `brush_wall_blocks_player`, `shotgun_kills_monster_at_torso_aim`, `monsters_drop_to_floor_and_never_float`, `monster_death_animates_and_leaves_corpse`, `player_death_drops_and_rolls_camera`, `trigger_teleport_moves_player_to_destination`, `monster_attacks_shots_sight_and_pain_emit_valid_wavs`
- `lq-gpu`: `splash::tests::font_atlas_rasterizes_all_supported_glyphs`
- `lq-audio`: `decodes_librequake_track02_ogg` (44.1 kHz stereo Ogg Vorbis decode via `lewton`)
- `lq-core`: `coord_conversion_and_angle_vectors`, `cvar_and_hasher`
- `lq-input`: `pad_detection_and_curve`, `config_roundtrip`
- `lq-pak`: `rejects_path_traversal`

---

## Workspace Architecture (9 Crates)

| Crate | Purpose | Key Features |
| :--- | :--- | :--- |
| [`crates/lq-core`](crates/lq-core) | Math, CVars, console, save schemas | Z-up → Y-up conversion, `QualityPreset` (`pi-low`, `classic-plus`, `ultra`), `CvarStore`, `StateHasher`, `LQRS_SAVE` v1 |
| [`crates/lq-pak`](crates/lq-pak) | Multi-layer VFS & asset decoders | `PAK`/`ZIP`/dir overlay with auto wrapper-folder stripping, **same-layer `.bsp`/`.lit` pairing (`read_pair`)**, path-traversal rejection, SHA-256 verifiers, `palette.lmp`, `WAD2`, `.mdl`, `.wav` |
| [`crates/lq-bsp`](crates/lq-bsp) | BSP & world data parser | **BSP29**, **2PSB**, **BSP2** (32-bit limits), `.lit` (`QLIT` v1), RLE PVS decompression, entities, optional `.nav` loader |
| [`crates/lq-qc`](crates/lq-qc) | Sandboxed QuakeC bytecode VM | `progs.dat` v6 parser, instruction budget (`250,000` ops), bounds-checked edicts, `qsextensions` / `checkextension` |
| [`crates/lq-sim`](crates/lq-sim) | Headless `72 Hz` simulation | Zero GPU/OS deps; 3-layer collision, `floor_z_below` grounding for monsters/pickups, monster death animations & corpses, crucified zombie props, `trigger_once`/`trigger_multiple`/`trigger_teleport`, player death camera drop & roll |
| [`crates/lq-gpu`](crates/lq-gpu) | `wgpu 24` GPU-offloaded renderer | Compute cull & MDL skin shaders, lightmap atlas, dual-layer sky, animated liquids, `{` fence alpha, depth-cleared `.mdl` viewmodel, `SBAR`, Title Screen, `YOU DIED` overlay, CRT scanlines, `SplashRenderer` first-run download progress UI |
| [`crates/lq-audio`](crates/lq-audio) | Spatial 3D audio & music mixer | `cpal` 16-voice stereo WAV mixer (distance attenuation + pan) + looping Ogg Vorbis background music (`lewton`, LibreQuake `track02.ogg`–`track11.ogg`, async decode) |
| [`crates/lq-input`](crates/lq-input) | Keyboard, raw mouse & gamepads | `gilrs 0.11` (`wgi` Windows, `evdev` Linux/Pi, `IOKit` macOS), USB/BT Xbox, PS5 DualSense, PS4 DualShock 4, Switch Pro, Generic HID, deadzones/curves, auto-pause on disconnect, TOML config |
| [`crates/lq-app`](crates/lq-app) | `librequake-rs` binary | `winit 0.30` event loop, `downloader.rs` automatic first-run asset provisioning (`ureq`/`rustls`, `--fetch-assets`, `--no-download`), embedded window + macOS Dock icon, `--verify-pack`, `--benchmark`, `--screenshot`, `--agent-play` |

---

## Quick Start

### 1. Assets (Bundled LibreQuake + Optional Community Map Packs)
- **Release packages:** Bundle **LibreQuake `v0.10-beta`** (`pak0.pak`, `pak1.pak`, music, and license notices) directly inside the installer/archive so the game launches **immediately offline**.
- **Optional community map packs:** Open the Title Menu (`[Esc]`) and choose **`DOWNLOAD MAP PACKS`** (or pass `--fetch-assets`) to download and SHA-256-verify **Quake Mirrored v1.1**, **MC Quake Retrojam 3**, and **MC Quake 30th Jam** into your writable per-user data directory:
  - **macOS:** `~/Library/Application Support/librequake-rs/assets/`
  - **Linux / Raspberry Pi:** `~/.local/share/librequake-rs/assets/` (or `$XDG_DATA_HOME/librequake-rs/assets/`)
  - **Windows:** `%LOCALAPPDATA%\librequake-rs\assets\`
- If running a bare binary without bundled LibreQuake or `./assets/librequake`, first-run auto-download fetches LibreQuake + the directly hosted packs automatically.
- CLI flags: `--fetch-assets` forces a download/verification check; `--no-download` disables automatic downloads; `--base-dir <PATH>` overrides the LibreQuake directory.
- Alternatively, run `./scripts/fetch_assets.sh` (macOS / Linux / Raspberry Pi) or `.\scripts\fetch_assets.ps1` (Windows) manually to download into `./assets/`:
  - **LibreQuake `v0.10-beta`** (`assets/librequake/`)
  - **Quake Mirrored v1.1** (`assets/quake_mirrored/quake_mirrored_v1.1.zip`)
  - **MC Quake Retrojam 3** (`assets/mc_retrojam3/mc_retrojam3.zip`)
  - **MC Quake 30th Anniversary Jam** (`assets/mc_q30th_jam/mc_q30th_jam.zip`)

### 2. Build, Verify & Run

```bash
# Build release binary
cargo build --release

# Launch straight into live arcade Attract Mode (Quake Mirrored v1.1: e1m2 -> e2m1 -> e1m1 -> e4m1)
./target/release/librequake-rs

# Open directly into the multi-pack Choose Map browser
./target/release/librequake-rs --map-select

# Jump straight to Title Menu, pre-selecting Hard difficulty
./target/release/librequake-rs --title-screen --skill 2

# Load Retrojam 3 maps directly from CLI
./target/release/librequake-rs --mod-zip assets/mc_retrojam3/mc_retrojam3.zip --map mc_rj3_caffeinefreak

# Optional: mount another Quake mod pack instead (e.g. mc_q30th_jam)
./target/release/librequake-rs --mod-zip assets/mc_q30th_jam/mc_q30th_jam.zip

# Verify Quake Mirrored v1.1 SHA-256, progs.dat VM, and all 38 BSP29 maps
./target/release/librequake-rs --verify-pack

# Run autonomous gameplay & graphics verification agent
./target/release/librequake-rs --agent-play docs/agent_verify --width 1280 --height 720

# Run full unit & integration test suite (27/27 tests)
cargo test --workspace
```

---

## Cross-Platform Build Matrix

| Target OS / Arch | Graphics Backend | Audio Backend | Notes |
| :--- | :--- | :--- | :--- |
| **Linux `x86_64` / `aarch64`** | Vulkan (`wgpu`, GL fallback) | PipeWire / ALSA | Install `libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev pkg-config` |
| **Raspberry Pi OS (`arm64`)** | Vulkan (`v3dv` Pi 4/5) / GLES | PipeWire / ALSA | Auto-selects `pi-low` preset (caps atlas `≤ 4096`) |
| **Windows `x86_64`** | DX12 / Vulkan | WASAPI | `gilrs` `wgi` + `xinput` enabled automatically |
| **macOS `arm64` / `x86_64`** | Metal | CoreAudio | Tested on Apple M5 (`508.7 FPS` on mirrored `e1m1`) |

Cross-platform CI jobs live in [`.github/workflows/ci.yml`](.github/workflows/ci.yml).

App icon assets live in [`assets/icons/`](assets/icons/) (`librequake-rs.png`, `librequake-rs-256.png`, multi-size `librequake-rs.ico`, macOS `librequake-rs.icns`, and Linux `librequake-rs.desktop`). The icon is embedded directly into the binary for both `winit` window/taskbar icons and the runtime macOS Dock / Cmd+Tab icon.

---

## Attract Mode & Difficulty Levels

Launching `librequake-rs` without `--map` opens directly into **real-gameplay Arcade Attract Mode** (and leaving the Title Menu idle for 12 seconds automatically enters Attract Mode). The tactical AI agent (`crates/lq-app/src/attract.rs`) cycles every 30 seconds across **`e1m2` → `e2m1` → `e1m1` → `e4m1`** using real player health (no god mode), line-of-sight raycasts, 7-ray obstacle/cliff steering with edge braking, auto-weapon selection, circle-strafing, yaw/pitch aiming, and real enemy combat.

- **Attract Mode Controls:** `[←]/[→]` (or D-pad Left/Right) or `[1]`–`[4]` pick difficulty · `[Enter]` / `[Space]` / `[A]` / `[Start]` launch the game at that difficulty · `[N]` skips to the next demo map · `[Esc]` / `[M]` opens the Title Menu (`38` maps in campaign order: `start`, `e1m1`–`e1m8`, `e2m1`–`e2m7`, `e3m1`–`e3m7`, `e4m1`–`e4m8`, `end`, `dm1`–`dm6`).
- **Difficulty Tiers (persisted in `config.toml` & `--skill <0..3>`):**

| Tier | `--skill` | Mirrored `e1m2` Monsters | Alert Radius | Attack Cooldown | Move Speed | Damage Scale |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Easy** | `0` | `16` | `480 u` | `78 tics` | `62 u/s` | `0.75×` |
| **Normal** | `1` | `24` | `560 u` | `60 tics` | `75 u/s` | `1.00×` |
| **Hard** | `2` | `42` | `660 u` | `45 tics` | `92 u/s` | `1.30×` |
| **Nightmare** | `3` | `42` | `780 u` | `28 tics` | `112 u/s` | `1.60×` |

---

## Controls & USB / Bluetooth Gamepads

| Action | PS5 DualSense / PS4 | Xbox Series / One | Switch Pro / Generic | Keyboard + Mouse |
| :--- | :--- | :--- | :--- | :--- |
| **Move / Strafe** | Left Stick | Left Stick | Left Stick | `W` `A` `S` `D` |
| **Aim / Look** | Right Stick | Right Stick | Right Stick | Raw Mouse / `←` `→` |
| **Fire** | `R2` | `RT` | `ZR` / `R2` | Left Click / `Ctrl` |
| **Jump** | `Cross` | `A` | `B` / `South` | `Space` |
| **Cycle Weapon** | `L1` / `R1` | `LB` / `RB` | `L` / `R` | Mouse Wheel / `1`–`8` |
| **Menu / Pause** | `Options` | `Menu` | `+` / `Start` | `Esc` |

- **Engine Hotkeys:** `[F3]` CRT scanlines · `[F4]` Telemetry · `[F5]` Quick Save · `[F6]` Subtitles · `[F7]` Cycle Preset (`pi-low` / `classic-plus` / `ultra`) · `[F8]` Music ON/OFF · `[F9]` Quick Load · `[F10]` Noclip · `[F11]` God Mode · `[R]` / `[Space]` / `[Enter]` Restart (when dead; `[Esc]` returns to menu).
- **Linux / Raspberry Pi:** Add your user to the `input` group (`sudo usermod -aG input "$USER"`) for `evdev` USB/Bluetooth controller access.
- **TOML Config:** Persisted at `~/.config/librequake-rs/config.toml`.

---

## Licensing & Pinned Checksums

No third-party map packs, game archives, or proprietary id Software files are bundled in source control. Full author credits, per-map license notes, and upstream links live in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

| Component | License | Bundled in Git? | SHA-256 |
| :--- | :--- | :---: | :--- |
| **`librequake-rs` engine & icon** | **GPL-2.0-or-later** ([`LICENSE`](LICENSE)) | Yes | — |
| **LibreQuake `v0.10-beta`** (`lite.zip`) | **BSD-3-Clause** (assets) / **GPL-2.0-or-later** (QuakeC) | No in Git *(bundled in releases)* | commit `82565e9e…` |
| **Quake Mirrored v1.1** (`quake_mirrored_v1.1.zip`) | 2006 GPL-2.0 `.map` sources *(compiled BSPs embed id Software textures)* | No (`fetch_assets`) | `c2656c54…c8d5` |
| **MC Quake Retrojam 3** (`mc_retrojam3.zip`) | Mixed per-author (`CC-BY-4.0` / intact-package-only) | No (`fetch_assets`) | `28efa4c6…16fe` |
| **MC Quake 30th Jam** (`mc_q30th_jam.zip`) | GPL-2.0 (`progs.dat`) / mixed per-author maps | No (`fetch_assets`) | `195a2fe4…e5b6` |
