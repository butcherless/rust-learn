# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

A Cargo workspace that holds small proof-of-concept Rust projects. Each one is an independent package with its own `main`, tests and docs; they share one `Cargo.lock`, one `target/`, the toolchain and CI.

## Layout

- `apps/<name>/`: one binary package per project, with its own `README.md` and `CLAUDE.md` (architecture, library notes, project-specific rules). Read it before working on that project.
  - `apps/pr-checker`: lists the open pull requests of GitHub repositories, as a table or a TUI.
  - `apps/severance-pay-calculator`: calculates Spanish severance pay, in a TUI or as a printed report.
  - `apps/calendario-laboral` (binary `calendario`): a console work calendar stored in JSON. Its docs and user-facing text are in Spanish (RNF-07).
  - `apps/escrutinio`: a TUI of the Spanish general election count by province: a 2026 mock with simulated votes, or, with `--servicio`, the 2023 count served by escrutinio-servicio. Its docs and user-facing text are in Spanish; its rules are in `docs/requisitos-escrutinio.html`.
  - `apps/escrutinio-simulador`: a command that publishes the real 2023 polling-station results to Kafka over two hours, the first app of the escrutinio backend. Spanish like escrutinio, whose requirements document it follows.
  - `apps/escrutinio-servicio`: the service that consumes those polling stations from Kafka, stores them in PostgreSQL and serves the snapshots by province over HTTP (axum) and, at `GET /`, a static web page that polls them (plain HTML and JavaScript, no build). Spanish like escrutinio.
  - `apps/trainsim`: a railway control centre (CTC) simulator for a Madrid–Sevilla line: each train is an actor with its driver and PZB 90, the control post only knows what the axle counters, the train describer and the GSM-R radio tell it, and an axum web page paints the panel. Its docs and user-facing text are in Spanish; its rules are in `apps/trainsim/docs/especificacion-ctc.html`.
- `libs/<name>/`: shared libraries, without a `main`. Create one only when two projects really need the same code, keep it pure domain (no I/O), and declare it in `[workspace.dependencies]` with its path and version (a path without a version is a wildcard for `cargo deny`).
  - `libs/escrutinio-contrato`: the Kafka messages and the names of their topics, the polling-station validation, the snapshot and the 52 districts of 2023 (name, stations, census) shared by the escrutinio apps.
- Root `Cargo.toml` is a virtual manifest: `members = ["apps/*", "libs/*"]` and `[workspace.package]` (`version`, `edition`, `publish = false`), which members inherit with `field.workspace = true`. Dependencies stay in each member until a second one shares them; then move the version to `[workspace.dependencies]` and use `dep.workspace = true`. A member can add features on top with `dep = { workspace = true, features = [...] }`.
- Profiles (`[profile.*]`) only take effect in the root `Cargo.toml`.
- `compose/escrutinio.yaml`: the local Kafka (with both topics), PostgreSQL 17 and, with `--profile visor`, the Kafbat UI viewer for the escrutinio backend. CI starts its Kafka and PostgreSQL for escrutinio-servicio's integration tests; usage is in escrutinio-simulador's and escrutinio-servicio's READMEs.
- `rust-toolchain.toml` pins Rust 1.99.1, because 1.100.0 and 1.100.1 lower the line coverage that CI checks. TOOL-1 in `docs/recurring-tasks.md` has the measurements and when to go back to stable.
- Every crate has a single version in `Cargo.lock` except five transitive duplicates that come from upstream and can't be unified from here: `base64` 0.22/0.23 (wiremock, from its dev-dependency, vs the rest), `core-foundation` 0.9/0.10 (system-configuration vs rustls-platform-verifier, macOS only), `syn` 2/3 (derive_more and strum vs clap_derive), `wasi` 0.11/0.14 (mio vs whoami, wasm only) and `darling` 0.21/0.24 (enumset, from the dev-dependency roas, vs instability, from ratatui). Check with `cargo tree --workspace -d`; `cargo deny check` fails on any other duplicate outside dev-dependencies (`deny.toml` lists the allowed ones; it doesn't check dev-only ones such as `base64` and `darling`).
- `scripts/`: helper scripts for the maintainer, not part of any package or of CI. `scripts/check-updates.sh` lists the dependency updates that are pending, without changing anything. `scripts/outage-test.sh` runs escrutinio-servicio's whole load while PostgreSQL is stopped and then frozen, and checks the totals; it needs Docker and removes the compose containers, with their data.
- `docs/`: workspace documents. `docs/elecciones-2026/` has the data of the 29-11-2026 election (stations and census by province, the schedule and where it comes from) to prepare the 2026 simulation. `docs/recurring-tasks.md` lists the periodic reviews (code against SOLID, official docs, functional style, maintained and non-deprecated libraries and features, and duplication; CI efficiency and security). When asked to apply it, present a coded, prioritized plan first and apply only the approved actions, one commit each.
- `.cargo/config.toml` holds one run alias per app (`cargo pr`, `cargo sev`, `cargo cal`, `cargo esc`, `cargo esc-sim`, `cargo esc-srv`, `cargo esc-borrar`, `cargo esc-seguir`, `cargo ctc`).
- `.idea/` is ignored. The README explains how to open the workspace in IntelliJ.

## Commands

Run from the root. `-p` takes the package name (`[package] name`), not the directory. Each project's `CLAUDE.md` lists its own run flags and tests.

Build and run:

```bash
cargo build                                                   # every member, debug → target/debug/<package>
cargo build --release                                         # every member, optimized → target/release/<package>
cargo build -p <package>                                      # one member (add --release for optimized)
cargo run -p <package> -- <args>                              # build and run one app; args after `--` go to the program
cargo <alias> <args>                                          # same through the app's alias (.cargo/config.toml), options straight after it
./target/release/<package> <args>                             # run a release build without cargo
```

Check:

```bash
cargo test --workspace                                        # every member, offline
cargo test -p <package>                                       # one member
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all                                               # format; --check only reports, as CI does
cargo llvm-cov -p <package> --fail-under-lines 90             # what CI checks for each member; --open for HTML
cargo deny check                                              # advisories, licenses, duplicates and sources (deny.toml)
```

All members build into the root `target/`, never into `apps/<name>/target/`.

Binaries run with the current directory as their working directory, so relative paths (config, data files) resolve against wherever `cargo` was started. Tests that need a file use `env!("CARGO_MANIFEST_DIR")`.

CI (`.github/workflows/ci.yml`) runs on pushes to `main` and on PRs, with `--locked`:
- `lint`: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`, once.
- `deny`: `cargo deny check` with `deny.toml`: RustSec advisories, licenses (permissive ones only), duplicate versions and sources (crates.io only). A new license or duplicate has to be reviewed and added there. The workflow also runs every Monday, so new advisories show up without a push.
- `projects`: lists the members with `cargo metadata`, so a new app joins the matrix without editing the workflow.
- `build-and-test`, one job per member (`fail-fast: false`): `cargo build --release -p <package>`, then (for escrutinio-servicio only) the step that validates its OpenAPI document (`cargo test --release -p escrutinio-servicio --lib openapi`), then (also only for it) `docker compose -f compose/escrutinio.yaml up -d --wait kafka postgres` and `ESCRUTINIO_INTEGRACION=1`, then `cargo llvm-cov -p <package> --fail-under-lines 90`, which runs its unit and integration tests (not doctests, which need nightly), and the HTML report as the `coverage-html-<package>` artifact.

Workflow rules: actions are pinned to a commit SHA with the version in a comment, the toolchain and tools (`cargo-llvm-cov`, `cargo-deny`) have fixed versions, and matrix values reach scripts through `env`, never `${{ }}` inside `run`. After editing a workflow or `dependabot.yml`, run `zizmor .github/` (`brew install zizmor`); it should report no findings.

The 90% minimum applies to each project on its own, so a new project needs its own tests. Raise it when coverage grows rather than lowering it.

Dependabot (`.github/dependabot.yml`, `directory: "/"`) covers every member through the root `Cargo.lock`. Dependencies are updated whenever they're needed, by anyone, with no waiting period after a release (`cooldown: default-days: 0`). Dependabot groups minor and patch bumps into one weekly PR, because separate ones would conflict in the shared lockfile, plus one for GitHub Actions. Major bumps and crossterm minor bumps (it must match ratatui's crossterm) stay manual. For 0.x crates a "minor" bump can break the API, so read the CI result of that PR before merging it.

## Conventions

These apply to every project; each project's `CLAUDE.md` adds its own.

- No `unwrap`, `expect` or `panic!` outside tests, and no `_` wildcard when matching domain enums.
- Prefer a functional style: iterator chains, `Option`/`Result` combinators, and functions that take a value and return a new one instead of mutating shared state.
- Dependency injection uses generics over a port trait, not `dyn` or the `async-trait` crate.
- `anyhow` is allowed only in `main.rs`; library modules use `thiserror` enums.
- `thiserror` messages must not include their source, because `main` prints the full error chain with `{:#}` and the text would appear twice.

### Documentation

Each fact lives in one place; the others link to it.

- **README:** what a project does and how to use it (options, keys, configuration, exit codes). Usage never goes in a `CLAUDE.md`.
- **`CLAUDE.md`:** how the code is built and how to change it (rules, workflow, library notes, the module map). Internal rules never go in a README. The build, test and check commands are the one deliberate copy, because Claude only loads `CLAUDE.md` by itself.
- **Behaviour** of a project with a requirements document (calendario-laboral) is only there; its `CLAUDE.md` names the module and each module's `//!` rustdoc names the function that implements each rule.

### Tests

- Tests must not use the real network or need tokens. Use wiremock for HTTP clients and in-memory fakes for ports. The one exception is escrutinio-servicio's integration tests: they use the Kafka and PostgreSQL of `compose/escrutinio.yaml` on localhost, only with `ESCRUTINIO_INTEGRACION=1`, and skip otherwise.
- Share test builders instead of copying them: a `#[cfg(test)]` fixtures module for unit tests, and `tests/common/mod.rs` (included with `mod common;`) for integration tests.
- Literals in tests:
  - A text that several tests check (a status message, a warning) is a public constant in production. One test pins its exact value with a literal (`assert_eq!(LOADING, "Loading…")`), and the other tests use the constant. A wrong edit then fails one test, and a deliberate change touches two places.
  - Test data with no meaning of its own (sample URLs, the binary path) is a shared test constant or fixture, not a repeated literal.
  - External contracts (HTTP headers, API version, JSON fields) and whole expected views stay as literals in the test that specifies them: there the literal is the check, not a copy.
- Prefer table-driven tests over near-identical test functions: an array of cases, run with `for_each`, and an `assert_eq!` message naming the case.

## Git

Work, commit and push directly on `main`. Don't create feature branches unless the user asks for one.
