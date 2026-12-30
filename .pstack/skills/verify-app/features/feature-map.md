# Feature Map

- `tray-flyout`: Pure Rust Win32 tray icon (idle, VR active dot, T3-style blue update arrow) + Direct2D Windows 11 Acrylic flyout (`328 px`, Principal <-> inline Settings, zero nested modals, full-row clickable, zero layout shift, ES/EN auto-sync).
- `vr-engine-and-recovery`: Pure `VrSessionEngine` state machine, atomic `active_state.json` crash-safe journal written before OS mutations, automatic recovery on startup/exit/WM_ENDSESSION, emergency restore button.
- `wifi-and-timer`: Native `WlanSetInterface` (`background_scan_enabled = FALSE`, `media_streaming_mode = TRUE`) + `NtSetTimerResolution` (`0.5 ms`) + native SCM service control + process priority boost (`High`) + optional `wsl --shutdown`.
- `auto-vr-detection`: Hybrid zero-CPU-idle watcher (`OpenXR.log` `ReadDirectoryChangesW` + SteamVR/Meta/ALVR/custom `.exe` process check) with configurable hysteresis (`5s / 15s / 30s / 60s`) and manual override suppression.
- `auto-updater`: Passive GitHub Releases check (never during VR), T3-style `↑ vX.Y.Z` badge, WinHTTP download with single inline progress bar, Ed25519 + SHA-256 verification against embedded public key, silent Inno Setup self-upgrade after safely restoring VR state.
