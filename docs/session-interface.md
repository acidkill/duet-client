# Duet Client Session Interface

**Version 1.0.0** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION

Read `[SPEC]` and `[BUG]` blocks for authoritative facts.
Read `[NOTE]` for context if needed.
Treat `[?]` blocks as unverified.

## 1. D-Bus contract

**[SPEC]**
The service owns the following bus name and methods.

| Item | Value |
| --- | --- |
| Bus name | `io.github.acidkill.DuetLinux1` |
| Object path | `/io/github/acidkill/DuetLinux1` |
| Interface | `io.github.acidkill.DuetLinux1` |
| Method | `Start(s mode) → ()`; mode is `clone` or `extend` |
| Method | `Stop() → ()` |
| Read-only property | `State` — string |
| Read-only property | `Detail` — string |

The properties change together through `org.freedesktop.DBus.Properties.PropertiesChanged`. `Start` accepts the request before capture completes; invalid modes and busy or unavailable service requests return a D-Bus error.

A direct bus call can use these exact names:

```sh
busctl --user call io.github.acidkill.DuetLinux1 /io/github/acidkill/DuetLinux1 io.github.acidkill.DuetLinux1 Start s clone
busctl --user get-property io.github.acidkill.DuetLinux1 /io/github/acidkill/DuetLinux1 io.github.acidkill.DuetLinux1 State
busctl --user get-property io.github.acidkill.DuetLinux1 /io/github/acidkill/DuetLinux1 io.github.acidkill.DuetLinux1 Detail
busctl --user call io.github.acidkill.DuetLinux1 /io/github/acidkill/DuetLinux1 io.github.acidkill.DuetLinux1 Stop
```

## 2. State and detail values

**[SPEC]**
The service reports the following states and details.

| `State` | `Detail` | Meaning |
| --- | --- | --- |
| `idle` | `none` | No active session |
| `connecting` | `none` | A start request was accepted; waiting for the first frame |
| `clone` | `none` | Clone session wrote its first video frame |
| `extend` | `none` | Extend session wrote its first video frame |
| `error` | `session-failed` | Capture or an established session failed |
| `error` | `ipad-usb-unavailable` | USB discovery found no wired Apple device or could not reach `usbmuxd` |
| `error` | `duet-port-refused` | The device refused the Duet connection |

`none` is the ordinary detail for a service state. Error detail is a protocol token, not a diagnostic log.

## 3. Engine command line

**[SPEC]**
Run these commands from the Linux user session.

| Command | Behavior |
| --- | --- |
| `duet-engine serve` | Run the user-session D-Bus service |
| `duet-engine watch` | Print state changes as one state token per line |
| `duet-engine watch --details` | Print state and detail tokens per line |
| `duet-engine status` | Print a one-time `state detail` snapshot |
| `duet-engine clone` | Request Clone mode |
| `duet-engine extend` | Request Extend mode |
| `duet-engine disconnect` | Stop the current session; succeeds when no service owns the bus name |
| `duet-engine probe-usb` | Check USB discovery |
| `duet-engine probe-direct` | Check the direct transport |
| `duet-engine probe-stock-portal` | Check the stock ScreenCast portal route |
| `duet-engine preview clone` | Preview Clone capture without a Duet session |
| `duet-engine preview extend` | Preview Extend capture without a Duet session |
| `duet-engine help`, `duet-engine --help`, `duet-engine -h` | Print command usage |
| `duet-engine --version` | Print the engine version |

`watch` reports only `State`; `watch --details` reports `State Detail`. The bar uses the detailed watcher, while the legacy state-only output remains supported.

## 4. Watcher states and limits

**[SPEC]**
The watcher can report these synthetic snapshots.

| Watch output | Source |
| --- | --- |
| `idle engine-unavailable` | No running service or activatable service was found |
| `idle engine-activatable` | No running service owns the name, but D-Bus reports an activation entry; the watcher does not activate it |
| `idle engine-unavailable` from `status` | The status command found no running service |

`engine-unavailable` and `engine-activatable` are watcher details, not values exposed by the service's `Detail` property. The bar may show its local `action-failed` detail when its command could not start or exited unsuccessfully; that value is not sent by the engine.

The engine marks a mode active after its first video frame is written. This receipt does not confirm a visible image on the iPad; check the iPad display directly.

The engine owns USB, capture, the temporary Extend output and session state. The Omarchy card and optional Qt launcher request actions and observe the same user-session engine; CI and watcher output do not prove physical-device acceptance.

Keyboard, touch and Apple Pencil input from the iPad are unsupported. Keep raw captures, private logs, pairing records and device identifiers out of issues and pull requests; report sanitized state tokens instead.

[Omarchy installation, use and troubleshooting guide](omarchy.md) · [Repository overview](../README.md)

## 5. ScreenCast routing

**[SPEC]**
Clone uses the desktop's usual ScreenCast portal. On the supported Hyprland layout, Extend and `preview extend` start an isolated portal with the stock Hyprland share picker. This route needs the packaged picker and portal executables, D-Bus, compiled GSettings schemas, and the current Wayland and PipeWire sockets. When those prerequisites are absent, Extend uses the usual desktop portal. A declined selection or private portal startup failure does not trigger a second attempt on another portal.

Extend still needs a fresh selection in the host picker. Only the temporary Duet output is accepted. `duet-engine probe-stock-portal` checks the private portal route without creating an output or requesting screen capture.

## 6. Changelog

**[NOTE]**
- 1.0.0 · Added the D-Bus, CLI, watcher-state, first-frame and ScreenCast routing reference.
