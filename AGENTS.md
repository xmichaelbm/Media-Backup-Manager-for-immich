# AGENTS.md

Guidance for AI coding agents working in this repository.

## Project

egui desktop app (eframe) for downloading original photos and videos from a
self-hosted Immich server. Rust, stable toolchain. Development happens on
Linux; the app must keep building on Windows.

## Layout

- `src/main.rs` — egui app, download engine (worker threads + channels), UI.
  Still large: extract from it, don't grow it.
- `src/settings.rs` — settings persistence, DPAPI encryption (Windows),
  XDG paths (Linux). Its user-facing messages are German; keep them stable.
- `src/immich/` — `model.rs` (API data types) and `client.rs` (`ImmichClient`,
  all HTTP). The validation error strings in `ImmichClient::new` are
  user-facing; do not reword them.
- `src/download/plan.rs` — pure download planning: `DownloadJob`, file
  naming, deduplication. No I/O and no threads here.
- `src/album_view.rs` — reusable album/year view widgets with egui tests.

Dependencies flow one way: UI/engine → plan / immich / settings. `plan.rs`
must not depend on `main.rs` or egui.

## Invariants

- A photo shared between several selected albums or year folders is
  downloaded once per target folder. This is intended, documented in the
  README ("Duplicate handling" / "Umgang mit Dubletten") — do not treat it
  as a bug.
- Output file naming must stay deterministic (jobs sorted by folder,
  capture date, asset ID before suffixes are assigned). Tests in `plan.rs`
  enforce this.
- The README is bilingual (English + German sections); keep both in sync.

## Verification

- `cargo test` — all tests must pass; the dedup/naming tests live in
  `src/download/plan.rs`.
- `cargo fmt && cargo fmt --check`.
- The Windows DPAPI code path (`cfg(windows)` in `src/settings.rs`) cannot
  be compiled on Linux. `cargo check --target x86_64-pc-windows-gnu` fails
  on the `ring` crate in this environment — that is a toolchain limitation,
  not a code error. After touching `cfg(windows)` blocks, review them
  manually or verify on a Windows machine.

## House rules

- `.env` in the repo root contains real server credentials. It is
  gitignored; never commit it and never print its contents.
- User-facing UI strings are written as `if english { } else { }` pairs in
  `main.rs` — new strings need both languages.
- Commits are made by the human, not the agent. The agent stages changes,
  proposes a commit message (English, imperative, explaining the why), and
  leaves it for review; the user edits and commits.
