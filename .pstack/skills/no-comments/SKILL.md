---
name: no-comments
description: Zero-comment discipline for all shipped Rust and JS source files in vr-pulse.
---

# no-comments

Shipped source files under `crates/` and `scripts/` must contain zero `//` and `/* */` comments.
When tempted to write a comment:
1. Rename the function, constant, or type so the intent is self-evident.
2. Extract a named helper or newtype encoding the invariant.
3. Add a unit test proving the edge case.
