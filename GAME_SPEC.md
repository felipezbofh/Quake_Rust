# GAME_SPEC.md — `librequake-rs`: Multi-Pack Cross-Platform Quake Runtime in Rust

**Document Version:** 1.1.0  
**Engine License:** GPL-2.0-or-later ([`LICENSE`](LICENSE))  
**Third-Party Licensing & Checksums:** [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)  
**Reference Base Assets:** [LibreQuake `v0.10-beta`](https://github.com/lavenderdotpet/LibreQuake) (`lite.zip`, commit `82565e9e83e0001ec285050d77a115b4dad7486e`)  
**Default Map Pack:** Quake Mirrored v1.1 (`quake_mirrored_v1.1.zip`, 38 horizontally mirrored BSP29 maps)

---

## 1. Executive Summary & Scope

This specification defines **`librequake-rs`**, a memory-safe, cross-platform **Quake** runtime in **Rust** (`wgpu`, `winit`, `gilrs`, `cpal`, `lewton`) supporting **4 map packs (93+ playable maps)** via an in-game multi-pack **Choose Map** browser on top of open-licensed **LibreQuake** base assets.

Key architectural commitments:
- **Language & Safety:** Memory-safe 9-crate Rust workspace with strict separation between asset/BSP parsing, QuakeC VM, headless `72 Hz` simulation, GPU rendering/compute offloading, audio, and input.
- **Target Platforms:** Linux (`x86_64`), Raspberry Pi OS (`arm64`), Windows (`x86_64`), and macOS (`arm64` Apple Silicon; `x86_64` source builds).
- **GPU Offloading:** `wgpu 24` (Vulkan, Metal, DirectX 12, OpenGL ES fallback) with compute shaders (`cull.wgsl`, `mdl_skin.wgsl`), dynamic-offset moving brush models, colored `.lit` lightmap atlases, dual-layer sky, turbulent liquids, and depth-cleared `.mdl` viewmodels.
- **Controller Support:** First-class USB and Bluetooth support for Xbox (Series X|S, Xbox One), PlayStation 5 (DualSense), PlayStation 4 (DualShock 4), Switch Pro, and generic HID gamepads via `gilrs 0.11`.

---

## 2. Supported Map Packs (93+ Playable Maps)

No third-party map packs, game archives, or proprietary id Software files are bundled in Git. `scripts/fetch_assets.sh` / `scripts/fetch_assets.ps1` fetch and SHA-256-verify the 4 supported packs (LibreQuake is also bundled directly into release installers at CI build time). Full author credits and per-pack licensing terms are documented in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

| Tab | Map Pack | Format | Maps | Colored `.lit` | Archive / Source | SHA-256 |
| :--- | :--- | :---: | :---: | :---: | :--- | :--- |
| **`MIRRORED`** | **Quake Mirrored v1.1** *(default)* | BSP29 | `38` | — | `assets/quake_mirrored/quake_mirrored_v1.1.zip` | `c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5` |
| **`RETROJAM 3`** | **MC Quake Retrojam 3** | BSP29/BSP2 | `16` | `5` | `assets/mc_retrojam3/mc_retrojam3.zip` | `28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe` |
| **`30TH JAM`** | **MC Quake 30th Anniversary Jam** | BSP2 | `30` | `28` | `assets/mc_q30th_jam/mc_q30th_jam.zip` | `195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6` |
| **`LIBREQUAKE`** | **LibreQuake Base Campaign** | BSP29 | `9+` | Yes | `assets/librequake/` (`lite.zip`) | commit `82565e9e…` |

### 2.1 VFS, Bundled Base Assets & On-Demand Map Packs
- **Bundled LibreQuake + Writable User Packs (`downloader.rs` + `lq-gpu::SplashRenderer`):** Release installers bundle the BSD-3-Clause **LibreQuake `v0.10-beta`** runtime subset (`id1/pak0.pak`, `id1/pak1.pak`, `music/track02.ogg`–`track11.ogg`, and license notices) fetched at CI build time (never committed to Git) so every installed package launches **immediately offline**. Read-only `base_dir` resolution checks `<exe_dir>/assets/librequake`, `<exe_dir>/../Resources/assets/librequake` (macOS `.app`), `<exe_dir>/../share/librequake-rs/assets/librequake` (Linux/Flatpak), and system fallbacks, while writable community map packs always store under the per-user data directory (`dirs::data_local_dir()` / `dirs::data_dir()` under `librequake-rs/assets/`). Users can download **Quake Mirrored v1.1**, **MC Retrojam 3**, and **MC Quake 30th Jam** on demand from the Title Menu (**`DOWNLOAD MAP PACKS`**) or via `--fetch-assets` / `fetch_assets` scripts; bare binaries without bundled assets auto-download LibreQuake on first run. Supports `--no-download`.
- **Generic Mod Mounting (`lq-pak`):** Supports layered `PAK`, `ZIP`, and directory overlays with automatic single wrapper-folder stripping (`quake_mirrored/`, `mc_q30th_jam/`, etc.) and strict path-traversal rejection.
- **Same-Layer `.bsp`/`.lit` Pairing (`Vfs::read_pair`):** A `.lit` lightmap is loaded strictly from the **same** VFS layer as its `.bsp`, preventing un-mirrored or mismatched base-layer `.lit` files from bleeding onto override maps.
- **Pack Verification (`--verify-pack`):** Verifies SHA-256 checksums, QuakeC `progs.dat` execution in the sandboxed VM, and parses every BSP map in the active pack.

---

## 3. Rust Workspace Architecture (9 Crates)

```text
Quake_Rust/
├── Cargo.toml                  # Workspace members, feature flags, LTO/profile settings
├── GAME_SPEC.md                # This specification (v1.1.0)
├── LICENSE                     # GPL-2.0-or-later engine license + third-party summary
├── THIRD_PARTY_NOTICES.md      # Full per-pack credits, licenses, URLs & SHA-256 hashes
├── assets/icons/               # Cross-platform app icons (.png, .ico, .icns, .desktop)
├── packaging/                  # Inno Setup (.iss), WiX (.wxs), RPM (.spec), Flatpak (.yml), Info.plist.in
├── scripts/                    # fetch_assets.sh / fetch_assets.ps1
├── .github/workflows/          # ci.yml + release.yml
└── crates/
    ├── lq-core/                # Z-up -> Y-up math, CVars, QualityPreset, StateHasher, save envelopes
    ├── lq-pak/                 # Multi-layer VFS, read_pair, SHA-256 verifiers, WAD2/MDL/WAV/palette
    ├── lq-bsp/                 # BSP29, 2PSB, BSP2 parser, .lit (QLIT v1), PVS, entities, .nav loader
    ├── lq-qc/                  # Sandboxed QuakeC bytecode VM (progs.dat v6, 250k op budget)
    ├── lq-sim/                 # Headless 72 Hz simulation, 3-layer collision, AI, combat, death seq
    ├── lq-gpu/                 # wgpu 24 renderer, compute shaders, HUD, Title/Map/Death UI, SplashRenderer
    ├── lq-audio/               # cpal 16-voice spatial 3D WAV mixer + lewton Ogg Vorbis music loop
    ├── lq-input/               # Keyboard, raw mouse, USB/BT gamepads (gilrs 0.11), TOML config
    └── lq-app/                 # winit 0.30 app, downloader.rs, AttractAgent, MapPack discovery, icon, CLI
```

---

## 4. Implemented Gameplay & Rendering Features

- **Real-Gameplay Arcade Attract Mode (`attract.rs`):** Launches into live autonomous combat using real player health (no god mode), line-of-sight traces, 7-ray obstacle/cliff steering with edge braking, auto-weapon selection, circle-strafing, yaw/pitch aiming, spatial SFX, and per-pack playlists.
- **4-Tier Difficulty (`Easy` / `Normal` / `Hard` / `Nightmare`):** Authentic Quake `spawnflags` filtering (`256`/`512`/`1024`), `trigger_setskill`, alert radius, attack cooldown, move speed, and damage scaling.
- **Multi-Pack Choose Map Browser (`[M]` / `--map-select`):** 4-pack tab bar, map count, difficulty readout, scrollable map list with scrollbar, `[LIT]` badges for colored-lit maps, and live hub preview switching.
- **Collision & Grounding (`lq-sim`):** 3-layer player solidity (world hull 1 + solid brush entities + inset hull 0 envelope), swept sub-stepping, `floor_z_below` single-point grounding for ground monsters and pickups, 4-corner `SV_CheckBottom` footing, wall-mounted crucified zombie props (`spawnflags & 1`), `trigger_once`/`trigger_multiple`/`trigger_teleport`, and message-locked doors.
- **Monster & Player Death Sequences:** Per-monster `.mdl` stand/run/death frame sequences (corpses stay resting on the floor and fall under gravity if killed airborne); player death camera drops (`EYE_HEIGHT -> -10.0`), rolls sideways (`76°`), lowers/hides the weapon, plays death SFX, and shows a bold pure-ASCII **`YOU DIED`** overlay with restart/menu controls.
- **Audio (`lq-audio`):** Per-monster spatial 3D WAV cues for sight, melee attack, ranged fire, pain, and death across all 13 monster classes + player pain/death/weapon SFX + looping LibreQuake Ogg Vorbis music (`track02.ogg`–`track11.ogg`, `[F8]` toggle).
- **App Icon (`icon.rs`):** Custom dark-industrial emblem embedded directly into the binary for `winit` window/taskbar icons (`256×256`) and runtime macOS Dock / Cmd+Tab icon (`512×512`).
- **Quality Presets:** `pi-low`, `classic-plus`, `ultra` (hot-switched via `[F7]`).

---

## 5. Cross-Platform Targets & GitHub Release Packaging

Automated via [`.github/workflows/release.yml`](.github/workflows/release.yml) on every tag push (and manual `workflow_dispatch`):

| Target OS / Arch | Graphics Backend | Audio Backend | Published Release Packages |
| :--- | :--- | :--- | :--- |
| **Windows `x86_64`** | DX12 / Vulkan | WASAPI | **`.exe` installer** (Inno Setup), **`.msi` installer** (WiX) |
| **Linux `x86_64`** | Vulkan (`wgpu`, GL fallback) | PipeWire / ALSA | **`.flatpak`**, **`.rpm`**, **`.deb`**, **`.tar.gz`** |
| **Raspberry Pi OS (`arm64`)** | Vulkan (`v3dv` Pi 4/5) / GLES | PipeWire / ALSA | **`.deb`**, **`.tar.gz`** |
| **macOS `arm64`** | Metal | CoreAudio | **`.dmg`**, **`.zip`** *(Developer ID signed + notarized when Apple secrets are configured; otherwise ad-hoc signed with Gatekeeper `xattr` instructions)* |

- All releases also publish `SHA256SUMS.txt`.
- Because macOS blocks downloaded unsigned/ad-hoc `.app` bundles under Gatekeeper, both `README.md` and the release notes document:
  ```bash
  xattr -dr com.apple.quarantine "/Applications/librequake-rs.app"
  ```

---

## 6. Gamepad Support (USB & Bluetooth)

- **Supported Hardware:** Xbox Series X|S / One, PlayStation 5 DualSense, PlayStation 4 DualShock 4, Nintendo Switch Pro, and Generic HID pads via `gilrs 0.11` (`wgi`, `evdev`, `IOKit`).
- **Features:** Hot-plug connect/disconnect with auto-pause on disconnect, configurable deadzones & look curves (`~/.config/librequake-rs/config.toml`), and automatic per-controller button prompt glyphs.

---

## 7. Security, Supply Chain & Accessibility

- **Path-Traversal Protection:** Rejects `..`, absolute paths, drive letters, and NUL bytes inside ZIP/PAK archives; first-run extraction in `downloader.rs` strictly uses `enclosed_name()`.
- **Checksum Verification:** `downloader.rs` (first-run), `fetch_assets.sh` / `fetch_assets.ps1`, and `--verify-pack` enforce SHA-256 checksums for downloaded archives.
- **QuakeC Sandboxing:** Instruction budget (`250,000` ops) and bounds-checked edicts.
- **Accessibility:** Pure-ASCII `CONCHARS` UI, optional subtitles (`[F6]`), CRT scanline toggle (`[F3]`), FOV control, headbob scale, independent SFX/music volume buses, and `[F4]` telemetry.

---

## 8. Delivery Status

- **M1 — Asset & BSP2/BSP29 Foundation:** Complete (`lq-pak` + `lq-bsp`, 93+ maps parsed across all 4 packs).
- **M2 — QuakeC & Core Sim:** Complete (`lq-qc` + `lq-sim`, 72 Hz physics, AI, combat, death sequences, grounding).
- **M3 — GPU Offload Renderer:** Complete (`lq-gpu`, 508.7 FPS on mirrored `e1m1` / 473.8 FPS on `e1m2` on Apple M5 Metal).
- **M4 — Gamepad, Audio, Icon & Multi-Pack UI:** Complete (`lq-input`, `lq-audio`, embedded icon, Attract Mode, Choose Map browser).
- **M5 — Cross-Platform Packaging & Release CI:** Complete (`.github/workflows/ci.yml`, `.github/workflows/release.yml`, `packaging/`).
