# Third-Party Notices, Licensing & Pinned Upstream References

> **Redistribution Policy:** No third-party map packs, game archives, or proprietary
> id Software files (`id1/pak0.pak`, `id1/pak1.pak`, etc.) are bundled in this Git
> repository. All external archives are listed in `.gitignore`.
>
> - **Release installers** bundle the BSD-3-Clause / GPL-2.0-or-later **LibreQuake
>   `v0.10-beta`** runtime subset (`pak0.pak`, `pak1.pak`, `music/track02.ogg`–`track11.ogg`,
>   and full upstream license notices under `id1/licenses/`) fetched at CI build time for
>   instant offline play.
> - **Community map packs** (Quake Mirrored v1.1, MC Retrojam 3, MC Quake 30th Jam) are
>   never bundled; users can download them on demand via **`DOWNLOAD MAP PACKS`** in the
>   Title Menu, `--fetch-assets`, or `scripts/fetch_assets.sh` / `scripts/fetch_assets.ps1`.
>
> **Related Docs:** [`GAME_SPEC.md`](GAME_SPEC.md) (v1.1.0) · [`LICENSE`](LICENSE) · [`README.md`](README.md)

---

## 0. Engine, App Icon & Rust Dependencies (`librequake-rs`)
- **Engine & Icon License:** **GPL-2.0-or-later** (see [`LICENSE`](LICENSE)).
- **Scope:** All Rust source code across `crates/`, WGSL shaders, build/packaging
  scripts, and the original dark-industrial crest icon under `assets/icons/`.
- **Runtime Crates:** Built on open-source GPL-2.0-compatible Rust crates declared
  in `Cargo.toml` and pinned in `Cargo.lock` (including `wgpu`, `winit`, `glam`,
  `bytemuck`, `gilrs`, `cpal`, `lewton`, `image`, `zip`, `sha2`, `ureq` with
  `rustls`/`ring`/`webpki-roots`, `dirs`, `clap`, `serde`, `toml`, `tracing`,
  `anyhow`, `thiserror`, and macOS `objc2*` bindings).

---

## 1. LibreQuake (`v0.10-beta`)
- **Repository:** https://github.com/lavenderdotpet/LibreQuake
- **Pinned Release:** `v0.10-beta` (`lite.zip`)
- **Reference HEAD Commit:** `82565e9e83e0001ec285050d77a115b4dad7486e`
- **Download URL:** https://github.com/lavenderdotpet/LibreQuake/releases/download/v0.10-beta/lite.zip
- **Licenses** *(per bundled `docs/README-IMPORTANT-LICENCE-INFO`)*:
  - **BSD-3-Clause:** Models, textures, maps, and sounds (incorporating LibreQuake,
    Freedoom, and Blasphemer open-licensed assets; see `docs/librequake-docs/COPYING`,
    `docs/freedoom-docs/COPYING.adoc`, and `docs/blasphemer-docs/COPYING.md`).
  - **GPL-2.0-or-later:** QuakeC source, `progs.dat`, and `pop.lmp` (see
    `docs/misc-docs/COPYING`, `docs/misc-docs/LibreProgsDeluxe.md`, and
    `docs/misc-docs/pop.lmp.md`).
- **Usage:** Open-licensed base `id1/` PAK, `palette.lmp`, `gfx.wad`, `.mdl`, `.wav`,
  and looping Ogg Vorbis music (`track02.ogg`–`track11.ogg`). Bundled inside release
  installers at CI build time along with `id1/licenses/` (`README-IMPORTANT-LICENCE-INFO`,
  `LIBREQUAKE-COPYING`, `FREEDOOM-COPYING.adoc`, `BLASPHEMER-COPYING.md`, `PROGS-COPYING`).

---

## 2. Quake Mirrored v1.1 (`quake_mirrored_v1.1.zip`)
- **Authors:** **id Software** (original Quake levels) & **Mars** (horizontally mirrored versions)
- **Release Date:** `2026-06-22`
- **ModDB Page:** https://www.moddb.com/games/quake/addons/quake-mirrored-v11
- **Primary URL (Quaddicted):** https://www.quaddicted.com/files/by-sha256/c2/c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5/quake_mirrored_v1.1.zip
- **Mirror URL:** https://x901.net/quaddictedfiles/quake_mirrored_v1.1.zip
- **Archive SHA-256:** `c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5`
- **Licensing Note:** Compiled from the **Original Quake Map Sources** released under
  **GPL-2.0** by John Romero / id Software in October 2006. **Important:** Compiled `.bsp`
  files inside this archive embed classic id Software wall/surface textures
  (© id Software / ZeniMax Media), which are **not** open-licensed. See `info.txt`
  inside the archive. **Not bundled in source control** — fetched separately for
  personal use.
- **Usage:** 38 horizontally mirrored BSP29 maps (`start`, `e1m1`–`e4m8`, `end`, `dm1`–`dm6`).

---

## 3. Map-Center Quake Retrojam 3 (`mc_retrojam3.zip`)
- **Organizer:** **Map-Center** (hosted by Sprony & Sock)
- **ModDB Page:** https://www.moddb.com/games/quake/addons/map-center-quake-retrojam-3
- **Primary URL (Quaddicted):** https://www.quaddicted.com/files/by-sha256/28/28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe/mc_retrojam3.zip
- **Mirror URL:** https://x901.net/quaddictedfiles/mc_retrojam3.zip
- **Archive SHA-256:** `28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe`
- **Credited Map Authors (15 mappers + hub):**
  `alexUnder Ros`, `Caffeine Freak`, `DetroHogga`, `Doritos420`, `Grue`, `HOLE`,
  `IcoShee`, `iLike80sRock`, `Kaz115`, `Defective Null`, `PuLSaR`, `sndein`,
  `textfish`, `WarrenM`, `ZetaByt`
- **Licenses** *(mixed per-author terms; see `docs/*.txt` inside the archive)*:
  - **CC-BY-4.0:** `DetroHogga`, `IcoShee`, `Kaz115`, `PuLSaR`, `sndein`, `WarrenM`.
  - **Permissive reuse with attribution:** `iLike80sRock`.
  - **Intact-package-only / All Rights Reserved:** `textfish` (explicitly restricts
    distribution to the intact Retrojam 3 package without permission) and authors
    whose individual readmes do not grant a separate open license (`alexUnder Ros`,
    `Caffeine Freak`, `Doritos420`, `Grue`, `HOLE`, `Defective Null`, `ZetaByt`).
- **Usage:** 16 BSP/BSP2 maps (1 hub + 15 maps, 5 with colored `.lit`). **Not bundled in source control.**

---

## 4. Map-Center's Quake 30th Anniversary Jam (`mc_q30th_jam.zip`)
- **Organizer:** **Map-Center**
- **Source Entry:** https://www.quaddicted.com/db/v2/maps/195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6
- **Release Date:** `2026-06-07`
- **Primary URL (Quaddicted):** https://www.quaddicted.com/files/by-sha256/19/195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6/mc_q30th_jam.zip
- **Mirror URL:** https://x901.net/quaddictedfiles/mc_q30th_jam.zip
- **Archive SHA-256:** `195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6`
- **Custom `progs.dat` SHA-256 prefix:** `c50db4a`
- **Licenses:**
  - **GPL-2.0 (`progs_src/` & `progs.dat`):** Cleaned-up Quake id1 v1.01 QuakeC
    source released under GPL by id Software (see `progs_src/COPYING` and
    `progs_src/README.md` inside the archive).
  - **Mixed per-author terms (individual maps):** Individual maps retain their
    respective authors' copyrights and intact-package distribution terms (see
    `docs/*.txt` inside the archive).
- **Usage:** 30-map BSP2 + `.lit` jam campaign (1 start hub, 1 boss map, 28 regular maps).
  **Not bundled in source control.**
