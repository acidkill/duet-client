# Duet Client Omarchy plugin

**Version 1.0.0** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION

Read `[SPEC]` and `[BUG]` blocks for authoritative facts.
Read `[NOTE]` for context if needed.
Treat `[?]` blocks as unverified.

## 1. Requirements

**[SPEC]**
- Plugin ID is `acidkill.duet`.
- The plugin uses Omarchy’s native bar UI and communicates with the Duet Client Rust engine through the user-session service.
- Install a matching engine on the Linux host. Open the original Duet Display app on one unlocked USB-connected iPad.
- The Qt launcher is optional for day-to-day use of the bar card.

[Omarchy](https://omarchy.org/) · [Omarchy shell plugin manual](https://omarchy.org/manual/shell-plugins/) · [Duet Display for iPad](https://apps.apple.com/us/app/duet-display/id935754064)

## 2. Quick actions

**[SPEC]**
Choose an action in the Duet Client card.

| Action | Behavior |
| --- | --- |
| **Clone screen** | Choose a physical monitor in the system picker |
| **Extend desktop** | Choose the temporary `Duet-…` output in the system picker |
| **Cancel** | Stop a connection attempt |
| **Disconnect** | End an active display session |

Closing the card with Escape or a click outside leaves the session running. On the iPad, check that the picture is visible after the card shows the active mode.

## 3. Install, update and remove

**[SPEC]**
- The export contains the QML bar integration, its English strings and the license. Install the engine separately from the corresponding source checkout.
- Validate an exported plugin directory with `omarchy plugin validate PATH` before installing.
- Disable the plugin with `omarchy plugin disable acidkill.duet` before removing it. Follow the guide to back up an existing installation or remove its companion engine.

[Full installation, troubleshooting and rollback guide](https://github.com/acidkill/duet-client/blob/main/docs/omarchy.md)

## 4. Troubleshooting

**[SPEC]**
- **Service unavailable** · Check that the matching engine is installed and use **Check again**.
- **Connection error** · Read the detail under the status. Confirm that the device is unlocked, Duet is open and the USB cable carries data, then choose the mode again.
- Neither mode provides keyboard, touch or Apple Pencil input from the iPad.

## 5. License

**[SPEC]**
The export includes the [MIT license and Omarchy template attribution](https://github.com/acidkill/duet-client/blob/main/LICENSE). Duet Display is a third-party product.

## 6. Changelog

**[NOTE]**
- 1.0.0 · Converted the standalone guide to HADS and documented the bar actions and companion engine.
