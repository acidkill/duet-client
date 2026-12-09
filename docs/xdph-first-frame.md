# Optional XDPH first-frame recovery
**Version 1.0.1** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION
Read `[SPEC]` and `[BUG]` blocks as authoritative facts. Read `[NOTE]` for context. Treat `[?]` blocks as unverified.

## 1. About this recovery

**[NOTE]**
This is an optional recovery for a blank Extend output on **XDPH 1.5.0**. It is not required for a standard Duet Client installation. The pinned patch requests a full copy until the selected monitor delivers a frame, then resumes damage-based capture. The normal screen-sharing picker still asks for consent.

The patch includes upstream XDPH material from commit `d1467fea8d1895cb7835829c2fbb271a0d37760a`, under BSD-3-Clause. See the accompanying [upstream license](../patches/LICENSE-XDPH).

Bench evidence for this workaround is limited to the XDPH 1.5.0 scenario; it does not establish behavior for other versions or setups.

## 2. Build the pinned backend

**[SPEC]**
The build is pinned to XDPH v1.5.0 commit `d1467fea8d1895cb7835829c2fbb271a0d37760a` and uses the [Arch 1.5.0-3 build dependencies](https://gitlab.archlinux.org/archlinux/packaging/packages/xdg-desktop-portal-hyprland/-/blob/1.5.0-3/PKGBUILD). Install those dependencies and Ninja before starting. Run the following command from the Duet Linux checkout, which contains `patches/xdph-v1.5.0-first-ready.patch`.

The downloads are checked against the pinned SHA-256 hashes before they are unpacked or built.

```sh
sh -eu <<'BUILD_DUET_XDPH'
patch="$PWD/patches/xdph-v1.5.0-first-ready.patch"
work="$(mktemp -d)"
cd "$work"
curl -fsSL -o xdph.tar.gz https://codeload.github.com/hyprwm/xdg-desktop-portal-hyprland/tar.gz/refs/tags/v1.5.0
curl -fsSL -o protocols.tar.gz https://codeload.github.com/hyprwm/hyprland-protocols/tar.gz/044a434ec371f985655389bcef09286b1af3d77c
sha256sum -c <<'CHECKSUMS'
8f9eddad706b0bbca2dc24f9894e07969ec5aed163249d6eac3932cfaf38e6a9  xdph.tar.gz
da075667ab2aecb271f6cbd49490f14c725f417d7522c49269decf7f14431d3e  protocols.tar.gz
CHECKSUMS
mkdir source protocols
bsdtar -xf xdph.tar.gz --strip-components 1 -C source
bsdtar -xf protocols.tar.gz --strip-components 1 -C protocols
rmdir source/subprojects/hyprland-protocols
ln -s ../../protocols source/subprojects/hyprland-protocols
git -C source apply "$patch"
cmake -S source -B build -G Ninja -D CMAKE_BUILD_TYPE=Release \
  -D CMAKE_INSTALL_PREFIX=/usr -D CMAKE_INSTALL_LIBEXECDIR=/usr/lib
cmake --build build --target xdg-desktop-portal-hyprland
destination="$HOME/.local/lib/duet-linux/xdph-first-ready-v1.5.0"
install -Dm755 build/xdg-desktop-portal-hyprland "$destination/xdg-desktop-portal-hyprland"
install -Dm644 source/LICENSE "$destination/LICENSE"
BUILD_DUET_XDPH
```

The build runs in a temporary directory. The installed executable and its license remain at `~/.local/lib/duet-linux/xdph-first-ready-v1.5.0/`.

## 3. Enable the backend for Duet

**[SPEC]**
Disconnect any active Duet session before restarting the user service. If `first-ready.conf` already exists, review it before changing the override. The command below creates the file only when the destination is free; it does not overwrite an existing drop-in.

```sh
sh -eu <<'DUET_DROP_IN'
drop_in="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/duet-engine.service.d"
install -d "$drop_in"
draft="$(mktemp "$drop_in/.first-ready.XXXXXX")"
trap 'rm -f -- "$draft"' EXIT
cat > "$draft" <<'DUET_SERVICE'
[Service]
Environment="DUET_XDPH_BACKEND=%h/.local/lib/duet-linux/xdph-first-ready-v1.5.0/xdg-desktop-portal-hyprland"
DUET_SERVICE
ln -T -- "$draft" "$drop_in/first-ready.conf"
systemctl --user daemon-reload
systemctl --user restart duet-engine.service
DUET_DROP_IN
```

Open the Duet Client card and choose **Extend desktop**. If the private backend path is invalid, the supported private portal startup reports an error.

## 4. Restore the packaged backend

**[SPEC]**
Disconnect Duet. Remove only the `first-ready.conf` file created above, then reload and restart the user service:

```sh
rm -- "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/duet-engine.service.d/first-ready.conf"
systemctl --user daemon-reload
systemctl --user restart duet-engine.service
```

The drop-in directory may remain empty. Keep the privately built executable until you have confirmed that the packaged backend works again; remove it only if no other configuration uses it.

## 5. Changelog

**[NOTE]**
- 1.0.1 · 2026-12-09 · Clarified the upstream BSD-3-Clause license for the optional patch.
- 1.0.0 · 2026-12-09 · Split optional XDPH 1.5.0 recovery into a version-pinned guide with its build integrity checks and rollback.
