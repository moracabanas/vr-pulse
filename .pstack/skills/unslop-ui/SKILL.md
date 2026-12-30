---
name: unslop-ui
description: 10 concrete UI hygiene rules enforced on the Windows 11 Direct2D Acrylic tray flyout.
---

# unslop-ui

1. No colored left borders on cards or rows.
2. Delete extra text: no redundant subtitles beneath self-explanatory labels.
3. Never nest modals: use inline editing and inline confirmation inside `Settings` (including the `Pause in VR Mode` page) or open `config.toml` directly.
4. Write plain, direct copy in ES and EN.
5. Critique it, then delete more: keep main view minimal (VR Mode row + 2 checkboxes).
6. Badges are for exceptions only (`↑ vX.Y.Z` update pill or real error indicator).
7. No layout shift: fixed row heights and deterministic geometry between Idle and Active states; the VR Mode progress bar shares the fixed hero row.
8. Make the full row clickable with clean full-width hover feedback.
9. Study real Windows 11 apps (Quick Settings, EarTrumpet): `328 px` width, `12 px` outer corners, `DWMSBT_TRANSIENTWINDOW` Acrylic, Dark/Light auto-sync.
10. Use one unified progress/loading indicator during update downloads.
