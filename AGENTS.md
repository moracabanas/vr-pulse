# vr-pulse agent contract

Every contributor follows strict `pstack` and `dune` discipline. Encode repeated mistakes into types, lints, or scripts before adding prose.

## Mechanical rule table

| Rule | Enforced by | Fix path |
| --- | --- | --- |
| Zero comments in shipped code (Rust, JS) | `scripts/check-pstack.mjs` | Delete the comment, rename symbols for clarity, or encode the constraint in types/tests |
| Zero `.unwrap()`, `.expect()`, `panic!`, `todo!`, `unimplemented!`, `dbg!` outside tests | Workspace Clippy lints and `scripts/check-pstack.mjs` | Return `Result`, handle `Option` explicitly, or use safe fallbacks |
| Pure hexagonal domain core with zero OS/UI imports | `crates/vr-pulse-core/Cargo.toml` and `scripts/check-pstack.mjs` | Keep `crates/vr-pulse-core` free of `windows`, `std::process`, and UI crates |
| Windows adapter crate free of Direct2D/UI imports | `crates/vr-pulse-win/Cargo.toml` and `scripts/check-pstack.mjs` | Route all rendering through `crates/vr-pulse-app` |
| UI shell never invokes kernel/SCM/WLAN/timer APIs directly | `scripts/check-pstack.mjs` | Delegate OS mutations through `vr-pulse-core` engine and `vr-pulse-win` adapters |
| Strict 10 Unslop UI rules in flyout design | `.pstack/skills/unslop-ui/SKILL.md` and runtime visual checks | Zero colored left borders, plain single-line copy, zero nested modals, exception-only badges, zero layout shift, full-row clickable controls |
| Feature maps stay synced with runtime behavior | `scripts/check-pstack.mjs` and `.pstack/skills/verify-app/features/` | Update feature maps before shipping changes |

## Architecture constraints (Dune boundaries)

1. `crates/vr-pulse-core`: 100% pure domain logic (`AppConfig`, `VrSessionEngine`, `ActiveSnapshot`, `UpdateManifest` with Ed25519 + SHA-256 verification, ES/EN `I18n`, hexagonal trait ports).
2. `crates/vr-pulse-win`: Native Windows 11 OS adapters (`OpenSCManagerW`, `WlanSetInterface`, `NtSetTimerResolution`, `Toolhelp32`, `OpenXR.log` hybrid detector, elevated Scheduled Task, `WinHTTP` updater).
3. `crates/vr-pulse-app`: Pure Rust Win32 + Direct2D/DirectWrite Acrylic tray flyout (`~3–6 MB` RAM, zero WebView2, zero polling while flyout is hidden).
4. `crates/vr-pulse-signer`: Build/CI-only Ed25519 keygen and release manifest signer (private key never committed to git).

## Commands

```bash
node scripts/check-pstack.mjs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p vr-pulse-app
```

## Local skills

- `.pstack/skills/poteto-mode/SKILL.md`: verification-first workflow and anti-slop style.
- `.pstack/skills/no-comments/SKILL.md`: zero-comment discipline and constraint encoding.
- `.pstack/skills/correct/SKILL.md`: elevate repeated mistakes into architecture, types, or lints.
- `.pstack/skills/unslop-ui/SKILL.md`: 10 concrete UI hygiene rules enforced on the Windows 11 flyout.
- `.pstack/skills/verify-app/SKILL.md`: build, launch, live verification, and feature maps.
