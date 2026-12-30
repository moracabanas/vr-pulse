# VR Pulse

Ultra-lightweight pure-Rust native Windows 11 system tray app (`~3–6 MB RAM`, zero WebView2, `< 15 ms` flyout open) built to eliminate wireless and PCVR lag spikes automatically.

## Features

- **Native Windows 11 Acrylic Tray Flyout** (`windows-rs` + Direct2D + DirectWrite): crisp Dark/Light auto-sync, full-row clickable controls, zero layout shift, inline Settings (`Principal ↔ ⚙ Ajustes`) with zero nested modals.
- **One-click & Automatic VR Mode**:
  - **Start with Windows** (elevated Scheduled Task `VRPulseAutostart`, zero UAC popups).
  - **Auto-enable with VR games**: hybrid near-zero-CPU detector for SteamVR, Meta Link, Virtual Desktop OpenXR/VDXR (including UEVR), and custom executables with configurable exit hysteresis (`5 s / 15 s / 30 s / 60 s`). Type `vr:<exe>` in the pause list search to add a custom VR executable.
  - **Responsive activation**: a progress bar and current step text show while VR Mode turns on/off; the engine runs on its own worker thread so the window never freezes. Clicking the switch while turning on cancels and restores.
- **Pause in VR Mode** (`Settings -> Pause in VR Mode`):
  - Every entry has a switch and an × with inline confirmation, presets included. Entries whose service does not exist are marked `Not found on this PC`.
  - Instant search over running apps and services; a button widens it to Start Menu apps and all installed services. Only real apps/services can be added. Critical Windows processes and VR runtimes are excluded.
  - Apps are asked to close first and forced after 3 seconds; they reopen as the normal user, not as administrator. Microsoft Store apps are supported too.
  - Anything that could not be paused or restored is shown in the flyout.
- **Low-Latency VR Optimizations (all reversible & crash-safe)**:
  - Blocks Windows periodic Wi-Fi background scanning and enables low-latency media streaming via native `WlanSetInterface` (`wlan_intf_opcode_background_scan_enabled = FALSE`, `wlan_intf_opcode_media_streaming_mode = TRUE`).
  - Sets Windows timer resolution to `0.5 ms` (`NtSetTimerResolution`) strictly during VR sessions.
  - Pauses noisy background services (`Parsec`, `ApolloService`, `Moonlight`, `MixedRealityLink`, `CloudflareWARP`, `WSearch`, etc.) and apps (`qBittorrent`, `parsecd`) via native Win32 SCM & Toolhelp32 APIs, restoring them cleanly on exit.
  - Optional `wsl --shutdown` on VR activation.
  - Boosts VR runtimes and active VR game priority to `High`.
- **Crash-Safe Recovery Journal**: atomically saves active system state (`%LOCALAPPDATA%\vr-pulse\active_state.json`) before any mutation and automatically restores Wi-Fi scanning, timer resolution, and services after exit or unexpected power loss.
- **Signed Auto-Updates**: passive GitHub Releases check (never during VR), T3-style `↑ vX.Y.Z` update indicator in the tray icon and header, **Ed25519 + SHA-256** verification before running silent Inno Setup upgrade.
- **Live Hot-Reload**: edit `%APPDATA%\vr-pulse\config.toml` or add targets inline inside Settings.

## Architecture (`pstack` + `dune`)

- `crates/vr-pulse-core`: 100% pure domain logic, hexagonal ports, state machine, config, i18n (`ES`/`EN`), and Ed25519/SHA-256 verifier.
- `crates/vr-pulse-win`: Native Windows 11 adapters (`OpenSCManagerW`, `WlanSetInterface`, `NtSetTimerResolution`, `Toolhelp32`, `WinHTTP`).
- `crates/vr-pulse-app`: Win32 system tray + Direct2D/DirectWrite Windows 11 Acrylic flyout.
- `crates/vr-pulse-signer`: Build/CI-only Ed25519 keygen and release manifest signer.

## Build & Verify

```bash
node scripts/check-pstack.mjs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p vr-pulse-app
```
