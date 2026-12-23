---
name: add-project
description: Steps to add a new independent app to this repository, with or without its git history.
---

# Adding a project

1. Put it in `apps/<name>/`, where `<name>` is its package name. Bring its history with `git filter-repo --to-subdirectory-filter apps/<name>` (`brew install git-filter-repo`; git's own manual advises against `git filter-branch`) in a fresh clone, then merge it with `--allow-unrelated-histories`, or copy it if it has none.
2. Delete its `rust-toolchain.toml`, `.gitignore`, `.idea/` and CI files; the root ones apply. Keep its `Cargo.lock`. Add any file it must ignore (such as real data) to the root `.gitignore`.
3. Make its `Cargo.toml` complete, with its own versions and `publish = false`, and end it with an empty `[workspace]`. Don't depend on another app.
4. Add a run alias to `.cargo/config.toml` with `--manifest-path`, passing any data file by its path from the root.
5. Give it a `README.md` (usage) and a `CLAUDE.md` (commands, architecture, project rules) that link to the root ones instead of repeating them. Add it to the projects table in the root `README.md` and to the list under Layout in the root `CLAUDE.md`.
6. Run fmt, clippy, `cargo deny check` and `cargo llvm-cov --fail-under-lines 90` with `--manifest-path apps/<name>/Cargo.toml`. CI and Dependabot pick it up by themselves.
