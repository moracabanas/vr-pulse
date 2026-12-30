---
name: poteto-mode
description: Verification-first Rust and Windows systems engineering workflow for vr-pulse.
---

# poteto-mode

1. Keep `vr-pulse-core` 100% pure domain logic with hexagonal ports and zero OS/UI dependencies.
2. Never add prose rules when a lint, type, or check in `scripts/check-pstack.mjs` can enforce the invariant.
3. Prove every change at runtime: unit tests, clippy strict, `check-pstack.mjs`, live tray verification, and crash-safe restoration.
4. Keep shipped source code comment-free and free of `.unwrap()`, `.expect()`, and `panic!`.
