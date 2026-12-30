---
name: verify-app
description: End-to-end build, lint, unit test, live tray verification, and crash-safe restore checklist for vr-pulse.
---

# verify-app

1. Run `node scripts/check-pstack.mjs` (zero comments, zero unwrap/expect/panic, Dune crate boundaries, feature map coverage).
2. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
3. Launch `vr-pulse.exe` live, verify single-instance guard, capture flyout screenshots (Main and Settings), verify idle WorkingSet RAM `< 8 MB`. Use `vr-pulse.exe --verify-capture <dir>` for a hermetic screenshot run that never touches the real system.
4. Exercise live VR Mode ON -> verify WLAN BG scan OFF, timer 0.5 ms, services paused -> VR Mode OFF -> verify complete restoration.
5. Exercise crash-recovery from orphaned `active_state.json`.
