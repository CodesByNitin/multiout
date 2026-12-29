## Summary

<!-- Briefly explain what this pull request changes. -->

## Motivation

<!-- Why is this change needed? Link related issues (e.g., Fixes #12). -->

## Changes Made

- 

## Testing Performed

Distinguish clearly between automated checks and physical audio hardware tests:

- [ ] `cargo fmt -- --check` (in `src-tauri/`)
- [ ] `cargo clippy --all-targets -- -D warnings` (in `src-tauri/`)
- [ ] `cargo test` (in `src-tauri/`)
- [ ] `npm.cmd run typecheck`
- [ ] `npm.cmd run build`
- [ ] Real Windows audio hardware test (list devices & scenarios below, or note `N/A — docs/tooling only`)

**Hardware / manual test notes:**
<!-- e.g., Primary: Realtek speakers; Mirror: USB headset + Bluetooth headphones -->

## Screenshots / Recordings

<!-- Attach before/after screenshots for UI changes (or write "N/A"). -->

## Breaking Changes

- [ ] None
- [ ] Yes — describe migration impact below:

## Checklist

- [ ] Real-time audio threads remain free of allocations, blocking locks, file I/O, and sync logging (if audio code changed).
- [ ] IPC inputs are validated and Tauri capabilities remain minimal (if backend/IPC changed).
- [ ] Documentation (`README.md`, `docs/*.md`, `CHANGELOG.md`) is updated where needed.
- [ ] No unintended build artifacts, secrets, or personal data are included.
