# rust-learn

> Learn and have fun learning a new language to solve problems in a different way

Small proof-of-concept Rust projects in one repository. Each is independent, with its own
tests, README, `Cargo.toml`, `Cargo.lock` and `target/`; they share the toolchain, the dependency
policy (`deny.toml`) and CI. There is no Cargo workspace.

## Projects

| Project | Description | Run from the root |
|---|---|---|
| [pr-checker](apps/pr-checker) | Lists the open pull requests of GitHub repositories, as a table or a terminal UI | `cargo pr` |
| [severance-pay-calculator](apps/severance-pay-calculator) | Calculates Spanish severance pay, in a terminal UI or as a printed report | `cargo sev` |
| [calendario-laboral](apps/calendario-laboral) | A console work calendar (holidays, vacation, shifts, hours) stored in JSON, with year and month views | `cargo cal` |
| [escrutinio](apps/escrutinio) | The Spanish general election count by province in a terminal UI: a 2026 mock, or the 2023 count served by escrutinio-servicio | `cargo esc`, `cargo esc-seguir` |
| [escrutinio-simulador](apps/escrutinio-simulador) | Replays the 2023 election count polling station by polling station, publishing each one to Kafka | `cargo esc-sim` |
| [escrutinio-servicio](apps/escrutinio-servicio) | Consumes those polling stations, stores them in PostgreSQL and serves the totals by province over HTTP | `cargo esc-srv` |
| [trainsim](apps/trainsim) | A railway control centre simulator for two lines, Madrid – Sevilla (PZB 90) and Madrid – Valencia (ETCS level 2), with axle counters, Ks signals and GSM-R radio, in a web page | `cargo ctc` |

Each project's README explains its usage.

## Requirements

- Rust, through rustup (below). `rust-toolchain.toml` asks for the latest stable with clippy, rustfmt
  and `llvm-tools`.
- Coverage only: [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov),
  `brew install cargo-llvm-cov` or `cargo install cargo-llvm-cov --locked`.
- Dependency checks only: [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  `brew install cargo-deny` or `cargo install cargo-deny --locked`.
- The escrutinio backend only (simulator and service): Docker, for the Kafka and PostgreSQL of
  `compose/escrutinio.yaml`. Both apps build librdkafka from C sources, which the C toolchain below
  covers.

### Installing Rust (macOS and Linux)

The official installer is [rustup](https://rustup.rs). Avoid system or Homebrew `rust` packages:
they ignore `rust-toolchain.toml`.

1. A C linker: `xcode-select --install` on macOS; `sudo apt install build-essential curl` on
   Debian/Ubuntu or `sudo dnf install gcc curl` on Fedora.
2. rustup, with the default options:

   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   . "$HOME/.cargo/env"       # PATH for this shell; new shells get it from the profile
   ```

3. From this folder, the toolchain (any `cargo` command also installs it on first use):

   ```bash
   rustup toolchain install   # no arguments: what rust-toolchain.toml asks for
   rustc --version            # the latest stable
   ```

`rustup update stable` updates Rust and `rustup self update`, rustup; `rustup self uninstall` removes
it all.

## Build and run

Run every command from this folder, naming the project (`<project>` is a folder under `apps/`). There
is no `Cargo.toml` here, so a plain `cargo build` or `cargo test` fails, and `-p` doesn't choose a
project.

```bash
cargo build --manifest-path apps/<project>/Cargo.toml             # debug → apps/<project>/target/debug/
cargo build --release --manifest-path apps/<project>/Cargo.toml   # optimized → apps/<project>/target/release/
cargo run --manifest-path apps/<project>/Cargo.toml -- <args>     # build and run; args after `--` go to it
cargo pr                                                          # the same through each project's alias
cargo sev
cargo cal
```

The aliases are in [`.cargo/config.toml`](.cargo/config.toml). `cargo pr` and `cargo cal` also pass
the data file (`--config`, `--file`), because programs resolve relative paths against the folder
`cargo` runs from.

## Development

One project at a time (`<dir>` is `apps/<project>` or `libs/<library>`):

```bash
cargo test --manifest-path <dir>/Cargo.toml                      # offline
cargo clippy --manifest-path <dir>/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path <dir>/Cargo.toml                       # --check only reports
cargo llvm-cov --manifest-path <dir>/Cargo.toml --open           # tests, HTML coverage report
cargo deny --manifest-path <dir>/Cargo.toml check                # advisories, licenses, wildcards, sources
```

All of them, stopping at the first failure (the same loop works for the other commands):

```bash
for m in apps/*/Cargo.toml libs/*/Cargo.toml; do cargo test --manifest-path "$m" || break; done
```

### Dependencies

Each project has its own versions and `Cargo.lock`, so they are updated one at a time:

```bash
./scripts/check-updates.sh                           # what is pending in every project; changes nothing
cargo update --manifest-path <dir>/Cargo.toml        # minor and patch updates of one project
cargo tree --manifest-path <dir>/Cargo.toml -d       # crates it has in more than one version
```

A change to `libs/escrutinio-contrato` has to be tested in the three escrutinio apps too.

### Freeing disk space

Each project compiles its dependencies into its own `target/`, which can pass 1 GB. It is not
versioned and can be deleted at any time: the next build only takes longer.

```bash
du -sh apps/*/target libs/*/target                             # what each one takes
cargo clean --manifest-path <dir>/Cargo.toml --dry-run         # what would be deleted
cargo clean --manifest-path <dir>/Cargo.toml                   # one project: debug, release and coverage
for m in apps/*/Cargo.toml libs/*/Cargo.toml; do cargo clean --manifest-path "$m"; done   # all of them
```

A `target/` in this folder is left over from when the repository was a Cargo workspace. Nothing uses
it now, so delete it by hand.

### CI

CI runs on pushes to `main` and on pull requests: `cargo deny` (also every Monday), and per project
fmt, clippy, the release build and the tests with coverage, which fail below 90% and attach the
HTML report. Dependabot opens weekly pull requests for minor and patch updates, and for GitHub
Actions.

## IntelliJ IDEA

With the Rust plugin (or RustRover), **File → Open** this folder and attach each project in the
**Cargo** tool window (**Attach Cargo Project**, selecting its `Cargo.toml`). `.idea/` is not
versioned.

- **Run configurations:** a **Cargo** configuration with this folder as working directory and a
  command such as `run --manifest-path apps/calendario-laboral/Cargo.toml -- --file apps/calendario-laboral/calendario.json month`
  or `run --manifest-path apps/pr-checker/Cargo.toml -- --config apps/pr-checker/projects.toml` (with `GITHUB_TOKEN` in its
  environment).
- **Tests:** the gutter icons run a test or module; **Run with Coverage** shows coverage in the
  editor.
- **Terminal UIs:** `cargo pr --tui`, `cargo sev`, `cargo esc`, `cargo esc-seguir` and `cargo cal` `month`, `year` and `summary`
  need a real terminal: use the built-in **Terminal**, not the Run console.

## Layout

```
.cargo/config.toml  run aliases
apps/<project>/     one independent binary project each
libs/<library>/     shared libraries, used by path, once two projects need the same code (escrutinio-contrato)
compose/            Docker Compose files for local services (Kafka and PostgreSQL for escrutinio)
deny.toml           dependency policy, checked per project
docs/               repository documents, such as the recurring reviews
scripts/            maintenance scripts, such as the pending dependency updates
```

[CLAUDE.md](CLAUDE.md) holds the shared conventions, and each project's `CLAUDE.md` its
architecture. [docs/recurring-tasks.md](docs/recurring-tasks.md) lists the periodic code and CI
reviews.
