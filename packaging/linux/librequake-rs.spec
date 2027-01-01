%global debug_package %{nil}

Name:           librequake-rs
Version:        %{pkg_version}
Release:        1%{?dist}
Summary:        GPU-offloaded cross-platform Quake runtime in Rust
License:        GPL-2.0-or-later
URL:            https://github.com/felipezbofh/Quake_Rust
Requires:       alsa-lib, libudev, libxkbcommon, mesa-vulkan-drivers

%description
A memory-safe, GPU-offloaded Quake runtime written in Rust (wgpu, winit, gilrs,
cpal, lewton) with bundled LibreQuake v0.10-beta open base assets, multi-pack
map selection, real-gameplay Attract Mode, and USB/Bluetooth gamepad support.
Optional community map packs can be downloaded from the Title Menu or via
/usr/share/librequake-rs/scripts/fetch_assets.sh.

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}/usr/bin
mkdir -p %{buildroot}/usr/share/librequake-rs/scripts
mkdir -p %{buildroot}/usr/share/applications
mkdir -p %{buildroot}/usr/share/icons/hicolor/512x512/apps
mkdir -p %{buildroot}/usr/share/icons/hicolor/256x256/apps

install -m 0755 %{stage_dir}/librequake-rs %{buildroot}/usr/bin/librequake-rs
install -m 0755 %{stage_dir}/scripts/fetch_assets.sh %{buildroot}/usr/share/librequake-rs/scripts/fetch_assets.sh
install -m 0644 %{stage_dir}/README.md %{buildroot}/usr/share/librequake-rs/README.md
install -m 0644 %{stage_dir}/LICENSE %{buildroot}/usr/share/librequake-rs/LICENSE
install -m 0644 %{stage_dir}/THIRD_PARTY_NOTICES.md %{buildroot}/usr/share/librequake-rs/THIRD_PARTY_NOTICES.md
install -m 0644 %{stage_dir}/librequake-rs.desktop %{buildroot}/usr/share/applications/librequake-rs.desktop
install -m 0644 %{stage_dir}/librequake-rs.png %{buildroot}/usr/share/icons/hicolor/512x512/apps/librequake-rs.png
install -m 0644 %{stage_dir}/librequake-rs-256.png %{buildroot}/usr/share/icons/hicolor/256x256/apps/librequake-rs.png
mkdir -p %{buildroot}/usr/share/librequake-rs/assets
cp -r %{stage_dir}/assets/librequake %{buildroot}/usr/share/librequake-rs/assets/librequake

%files
/usr/bin/librequake-rs
/usr/share/librequake-rs/scripts/fetch_assets.sh
/usr/share/librequake-rs/README.md
/usr/share/librequake-rs/LICENSE
/usr/share/librequake-rs/THIRD_PARTY_NOTICES.md
/usr/share/librequake-rs/assets
/usr/share/applications/librequake-rs.desktop
/usr/share/icons/hicolor/512x512/apps/librequake-rs.png
/usr/share/icons/hicolor/256x256/apps/librequake-rs.png
