# Duet Client for Omarchy

[![Omarchy Marketplace – Verified snapshot](https://img.shields.io/badge/Omarchy%20Marketplace-Verified%20snapshot-238636)](https://plugins.omarchy.org/plugin.html?id=acidkill.duet)

[Duet Client in the Omarchy Marketplace](https://plugins.omarchy.org/plugin.html?id=acidkill.duet) lists the verified plugin v0.2.0 snapshot [c2892e9](https://github.com/acidkill/omarchy-duet-client/commit/c2892e91339e85bec47006ed85b43024a88cad54). The badge does not attest to newer plugin commits or the separate engine.

**Version 1.0.1** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION

Read `[SPEC]` and `[BUG]` blocks for authoritative facts.
Read `[NOTE]` for context if needed.
Treat `[?]` blocks as unverified.

## 1. Use your iPad as a wired display

**[SPEC]**
Duet Client is an independent Linux host for the original Duet Display iPad app. The Omarchy bar plugin offers two actions:

| Action | Select in the screen picker | What to expect on the iPad |
| --- | --- | --- |
| **Clone screen** | An existing monitor | The same desktop as the selected monitor |
| **Extend desktop** | The temporary `Duet-…` output | A separate desktop that can hold its own windows |

[Omarchy](https://omarchy.org/) · [Omarchy shell plugin manual](https://omarchy.org/manual/shell-plugins/) · [Duet Display](https://www.duetdisplay.com/) · [Duet Display for iPad](https://apps.apple.com/us/app/duet-display/id935754064)

**[NOTE]**
The extended display can sit below the laptop screen. Move the pointer across the shared edge to reach it.

![Identical content on both displays in Clone and a separate window on the iPad in Extend](docs/images/clone-and-extend.png)

## 2. Install and start

**[SPEC]**
The standalone [Omarchy bar plugin](https://github.com/acidkill/omarchy-duet-client) is distributed separately. This repository contains the engine, installation tools and the optional Qt launcher.

1. Install the Rust engine and the bar plugin from the same checkout. Follow the [Omarchy installation guide](docs/omarchy.md).
2. Connect one unlocked iPad using a USB data cable. Open the [Duet Display iPad app](https://apps.apple.com/us/app/duet-display/id935754064).
3. Open the **Duet Client** bar item, choose a mode and approve screen sharing in the system picker.
4. Reopen the card and choose **Disconnect** when finished.

**[NOTE]**
The preview shows the card in its disconnected state. It uses the shipped controls with simulated session data.

![Duet Client card with the Clone screen and Extend desktop actions](docs/images/quick-actions.png)

The USB cable carries the display stream. Choose the display source on the Linux host when the picker appears.

![A laptop and an iPad connected with one USB-C data cable](docs/images/wired-setup.png)

## 3. Compatibility and support

**[SPEC]**
- Target desktop is Omarchy with Hyprland and a Wayland session.
- The Rust engine manages USB, capture and the temporary Extend output. The Omarchy card and the optional Qt launcher control the same user-session service.
- A mode becomes active after the engine sends its first frame. Confirm picture quality on the iPad itself.
- Future work includes iPad keyboard, touch and Apple Pencil input. None are supported today.

**[NOTE]**
During isolated trials with an iPad Air 4, iPadOS 27.2 and Duet 3.3.1, both modes displayed desktop content. Clone text was readable, and a pointer crossed to the extended screen through the shared edge.

**[?]**
The current bar-led hardware acceptance still requires an observed image in both modes and repeatable USB reconnection. The earlier trials cover a single hardware and software combination.

## 4. Documentation

**[SPEC]**
- [Install, use, troubleshoot and remove the plugin](docs/omarchy.md)
- [Optional first-frame recovery for XDPH 1.5.0](docs/xdph-first-frame.md)
- [Session interface and command reference](docs/session-interface.md)
- [Contributing and testing](CONTRIBUTING.md)
- [Standalone plugin documentation](plugins/acidkill.duet/README.md)

## 5. License

**[SPEC]**
- This repository is licensed under [MIT](LICENSE), including the Omarchy template attribution stated in the license.
- The optional XDPH first-frame patch contains upstream material under [BSD-3-Clause](patches/LICENSE-XDPH). See the [pinned recovery guide](docs/xdph-first-frame.md).
- Duet Display is a third-party product. This project is independently developed.

## 6. Changelog

**[NOTE]**
- 1.0.1 · Clarified the separate BSD-3-Clause terms for the optional XDPH recovery patch.
- 1.0.0 · Restructured the documentation by task, added setup illustrations and linked the session reference and recovery guide. This is a documentation revision.
