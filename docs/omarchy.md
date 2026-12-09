# Install and use Duet Client on Omarchy
**Version 1.0.0** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION
Read `[SPEC]` and `[BUG]` blocks as authoritative facts. Read `[NOTE]` for context. Treat `[?]` blocks as unverified.

## 1. Before you start

**[SPEC]**
Duet Client is an independent Linux host for the original Duet Display iPad app. It targets Omarchy with Hyprland in a Wayland session. You need an Omarchy computer running Hyprland on Wayland, a USB data cable, an unlocked iPad with the official [Duet Display iPad app](https://apps.apple.com/us/app/duet-display/id935754064) installed, and a checkout of this repository.

![Laptop and iPad connected by USB](images/wired-setup.png)

For a source build, install Cargo, `libusbmuxd`, `openssl`, and `pkgconf` (Arch package names). Runtime dependencies include `usbmuxd`, `gst-plugin-pipewire`, `gst-plugins-base`, `gst-plugins-bad-libs`, `gst-plugins-ugly`, and the desktop ScreenCast portal. Check each required GStreamer element:

```sh
for element in pipewiresrc x264enc h264parse; do
  gst-inspect-1.0 "$element" || exit 1
done
```

## 2. Fresh installation

**[SPEC]**
Run these commands from this repository checkout in a terminal opened in your Omarchy Wayland session. Use this same checkout revision for both the engine and the bar plugin.

```sh
(
  set -eu
  bin/install-engine
  "$HOME/.local/bin/duet-engine" --version

  stage=$(mktemp -d)
  bin/export-plugin "$stage/plugin"
  omarchy plugin validate "$stage/plugin"
  mkdir -p "$HOME/.config/omarchy/plugins"
  mv --update=none-fail -T -- "$stage/plugin" "$HOME/.config/omarchy/plugins/acidkill.duet"
  rmdir -- "$stage"
  omarchy-shell shell rescanPlugins
  omarchy plugin enable acidkill.duet --section right
)
```

The engine installer registers the current user's systemd service and D-Bus activation files. It refuses to replace files whose contents differ. If it reports a conflict, stop and follow [Migrate an existing installation](#3-migrate-an-existing-installation). The block stops at the first failure. The plugin move refuses to replace an existing directory.

Open the **Duet Client** item in the Omarchy bar. The engine starts when the card requests a session.

## 3. Migrate an existing installation

**[SPEC]**
Disconnect Duet and back up each existing item outside Omarchy's plugin directory before replacing files:

- `~/.config/omarchy/plugins/acidkill.duet`
- `~/.local/bin/duet-engine`
- `~/.config/systemd/user/duet-engine.service`
- `~/.local/share/dbus-1/services/io.github.acidkill.DuetLinux1.service`
- `${XDG_STATE_HOME:-$HOME/.local/state}/duet-linux/engine-install.sha256`
- `~/.config/systemd/user/duet-engine.service.d/first-ready.conf`, if you created it

If `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, or `XDG_STATE_HOME` points elsewhere, back up the corresponding service, D-Bus, or installer receipt from that location. Keep the existing Omarchy layout entry. Stop the user service before replacing the engine:

```sh
systemctl --user stop duet-engine.service
```

If `bin/install-engine` reports that an existing file differs, verify the path in the message, move that file into the backup, and rerun the installer. Export and validate the new plugin before moving it into place. Move the old plugin directory into the backup first; the fresh-install `mv` command does not replace it. After reloading plugins, run `omarchy restart shell` only if the bar still shows the old card.

## 4. Connect an iPad

**[SPEC]**
1. Connect one unlocked iPad with the data cable.
2. Open the original [Duet Display iPad app](https://apps.apple.com/us/app/duet-display/id935754064) and leave it open.
3. Open **Duet Client** in the Omarchy bar and choose **Clone screen** or **Extend desktop**.
4. In the host screen picker, select the display and approve the screen-sharing request.

![Clone shows the same desktop; Extend provides a separate desktop](images/clone-and-extend.png)

| Mode | Select in the host screen picker | Result |
| --- | --- | --- |
| **Clone screen** | An existing monitor | The iPad shows the same desktop as that monitor. |
| **Extend desktop** | The temporary `Duet-…` output | The iPad is a separate desktop where you can place windows. |

The engine places the temporary Extend output below the active physical monitor when possible, or to its right if that space is occupied. Move the pointer across the shared edge to reach the other display.

Reopen the card and choose **Cancel** while it is connecting or **Disconnect** while a session is active. Escape or a click outside closes the card but leaves the session running. The engine reports a mode as active only after sending its first video frame; check the iPad screen to confirm the picture. Keyboard, touch, and Apple Pencil input from the iPad are not supported.

## 5. Check status and troubleshoot

**[SPEC]**
Run this in the same user session to watch engine state and detail:

```sh
duet-engine watch --details
```

The states are `idle`, `connecting`, `clone`, `extend`, and `error`. Press Ctrl+C to stop watching; use **Disconnect** in the card to stop the session.

The following `[BUG]` entries use typed error details emitted by the engine.

### `ipad-usb-unavailable`

**[BUG]**
- **Symptom:** A connection request fails before the session starts with this detail.
- **Cause:** USB discovery found no wired Apple device, or could not reach `usbmuxd`.
- **Fix:** Check that the cable carries data, reconnect and unlock the iPad, open Duet Display on it, and make sure `usbmuxd` is available in the user session.

### `duet-port-refused`

**[BUG]**
- **Symptom:** A connection request fails before the session starts with this detail.
- **Cause:** The iPad refused the Duet connection.
- **Fix:** Unlock the iPad, open Duet Display, leave it in the foreground, and try again.

### `session-failed`

**[BUG]**
- **Symptom:** The detail appears during capture or after a session has started.
- **Cause:** Capture or the established session failed.
- **Fix:** Disconnect, try the mode again, and make a fresh screen selection in the host picker. If it fails again, review the user's service log: `journalctl --user -u duet-engine.service -b --no-pager`.

### Blank Extend output on XDPH 1.5.0

**[NOTE]**
The optional recovery procedure builds a pinned private backend. It is not part of the standard installation. See [Optional XDPH first-frame recovery](xdph-first-frame.md) for its version limit, build steps, and rollback.

## 6. Remove Duet Client

**[SPEC]**
1. Disconnect in the card and wait for the session to stop.
2. Disable the plugin:
   ```sh
   omarchy plugin disable acidkill.duet
   ```
3. Move `~/.config/omarchy/plugins/acidkill.duet` outside the plugin directory as a backup if you may reinstall or roll back. Delete it only after checking the path and deciding you no longer need it.
4. Stop the user service, then remove only engine files recorded by the installer:
   ```sh
   systemctl --user stop duet-engine.service && bin/uninstall-engine
   ```
5. Reload plugins:
   ```sh
   omarchy-shell shell rescanPlugins
   ```

The uninstaller requires the user service to be inactive and verifies that installed files have not changed. If a file changed, it removes nothing. Review that file before deciding what to do.

## 7. Roll back an upgrade

**[SPEC]**
Verify the backup before changing the installation. Disconnect, then stop the user service and remove the files and receipt owned by the current installer:

```sh
systemctl --user stop duet-engine.service && bin/uninstall-engine
```

If stopping or uninstalling fails, resolve the error before restoring any files. After both commands succeed, restore the backed-up plugin directory, engine, systemd and D-Bus files to their original paths. Verify any files left at those paths before replacing them. Restore the backed-up `engine-install.sha256` receipt if the earlier installation had one. If there was no earlier receipt, leave the new receipt removed by `bin/uninstall-engine`. Restore `first-ready.conf` only if it belonged to the previous installation. If you restored a service unit, reload the user service manager and plugins:

```sh
systemctl --user daemon-reload
omarchy-shell shell rescanPlugins
```

If the bar still shows the upgraded card, run `omarchy restart shell`. For the optional first-frame backend, follow [its rollback steps](xdph-first-frame.md#4-restore-the-packaged-backend).

## 8. Official project links

**[SPEC]**
- [Omarchy](https://omarchy.org/)
- [Omarchy shell plugin manual](https://omarchy.org/manual/shell-plugins/)
- [Duet Display](https://www.duetdisplay.com/)
- [Duet Display iPad app in the App Store](https://apps.apple.com/us/app/duet-display/id935754064)

## 9. Changelog

**[NOTE]**
- 1.0.0 · 2026-12-09 · Reorganized installation, operation, troubleshooting, removal, and rollback as a task-first guide.
