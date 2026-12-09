# Contributing

**Version 1.0.0** · Duet Client contributors · 2026-12-09 · HADS 1.0.0

## AI READING INSTRUCTION

Read `[SPEC]` and `[BUG]` blocks for authoritative facts.
Read `[NOTE]` for context if needed.
Treat `[?]` blocks as unverified.

## 1. Prepare a change

**[SPEC]**
- Use a focused branch based on the current `main`; state the problem, scope and user effect.
- Keep code, tests and documentation together when they describe the same behavior.
- Write issues, pull requests and contributor-facing documentation in English.
- Keep `AGENTS.local.md`, private planning, device evidence and internal logs out of tracked source.

## 2. Build and verify

**[SPEC]**
Run the relevant checks from the repository root. CI runs the full set below; record every command you ran and its result, and list checks not run.

```sh
dbus-run-session -- bin/test
cargo fmt --manifest-path engine/Cargo.toml --check
cargo clippy --manifest-path engine/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path engine/Cargo.toml --locked
cargo build --manifest-path engine/Cargo.toml --locked
bash engine/tests/session-smoke.sh
python3 engine/tests/apple-usb-probe.py
```

The Qt check builds the app and runs CTest offscreen. The plugin checks in CI format and lint every QML file, run the plugin fixture check, export a package and validate it against pinned Omarchy:

```sh
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
ln -s "$PWD/.ci-omarchy/shell" "$scratch/qs"
for file in "$PWD"/plugins/acidkill.duet/*.qml; do
  /usr/lib/qt6/bin/qmlformat --indent-width 2 "$file" > "$scratch/formatted.qml"
  diff -u "$file" "$scratch/formatted.qml"
done
/usr/lib/qt6/bin/qmllint -I "$scratch" -I /usr/lib/qt6/qml -W 0 "$PWD"/plugins/acidkill.duet/*.qml
bin/test-plugin
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0="$PWD" bin/export-plugin "$scratch/plugin"
bash .ci-omarchy/bin/omarchy-plugin-validate "$scratch/plugin"
```

The CI definition is `.github/workflows/test.yml`. It pins the Arch container to `archlinux@sha256:0324bd70c1c4b19f8fbaf4e3e288445ca85fda2b511567e8696e6c395e6c6917`, the Arch package snapshot to `2026/12/08`, `actions/checkout` to `11d5960a326750d5838078e36cf38b85af677262`, and Omarchy to `7efcaf1359c8d35720708692a5b4d3c2297a2489`. Keep workflow inputs pinned when changing them.

Report pass, fail, errors, skips and not-run checks from the actual output; do not describe an aggregate CI result as proof that every test ran or passed. CI does not verify a physical iPad or visible image; report hardware results separately.

## 3. Review and submit

**[SPEC]**
- Describe the problem, changes, verification and limits in the pull request; keep unrelated changes out.
- Request review from someone other than the author and record the independent findings.
- Verify required pull request CI for the exact head SHA under review; a later push requires review and check evidence for the new head.
- Keep hardware acceptance separate from CI and code review.

## 4. Protect private data

**[SPEC]**
- Do not commit or post credentials, tokens, pairing records, device identifiers, private data, raw captures or internal logs.
- Keep private research and device evidence outside the checkout; use synthetic fixtures and sanitized examples in GitHub discussions.
- Preserve the MIT license and its Omarchy template attribution.

## 5. Changelog

**[NOTE]**
- 1.0.0 · Replaced the short contribution notes with the HADS contributor lifecycle, exact QML CI checks and pinned CI inputs.
