# Recurring tasks

## Goal

- Read this document and apply the steps to every project.
- Present the plan with coded, prioritized actions, to assess them and carry out the ones that add value.

## Code review

- Apply SOLID as it fits Rust, which has traits and no inheritance:
    - One responsibility per module and type.
    - Ports as traits, implemented by adapters and injected with generics (`S: PullRequestSource`).
    - Small traits; dependencies point inward (`main` → adapters → application → domain).
- Follow the official documentation: the Rust Book, the `std` docs, the
  [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/), and each crate's docs.rs page
  for the version in `Cargo.lock`.
- Use functional techniques where they make the code clearer:
    - Bindings without `mut`: functions that take a value and return a new one.
    - Algebraic data types (enums and structs) for every closed set of cases, instead of flags,
      strings or numeric codes.
    - Exhaustive `match`, without `_` on the project's own enums.
    - `Option` and `Result` with their combinators (`map`, `and_then`, `ok_or`, `?`) instead of
      sentinel values, `unwrap`, `expect` or `panic!`.
    - Closures and higher-order functions.
    - Lazy iterator chains (`map`, `filter`, `filter_map`, `flat_map`, `fold`), collected only at
      the end, instead of index loops.
    - `if`, `match` and blocks as expressions.
    - Traits for shared behavior, and standard ones (`Display`, `From`, `FromStr`) over ad hoc
      methods.
    - Type inference, with annotations only where they help the reader or the compiler.
- Use stable, maintained crates; `cargo deny check` and `cargo tree -d` show advisories
  and duplicates, per project.
- Keep the dependencies up to date. `scripts/check-updates.sh` lists what can move, sorted as minor,
  patch, held and breaking: for each project it runs `cargo update --dry-run` (what can move in its `Cargo.lock`) and
  `cargo outdated` (`cargo install cargo-outdated`; what is behind the latest release).
    - Apply the minor and patch bumps with `cargo update` in each project, raise the minimum of each direct
      dependency that moved, and build and test (with the integration tests of
      escrutinio-servicio) before committing.
    - Don't force a transitive dependency that another crate pins with `=`: leave it until that
      crate releases a new version, and don't add it to a `Cargo.toml` or use `[patch]` to move it.
      `cargo update -p <crate> --precise <version>` says which crate pins it. Today: `matchit`
      (`axum` pins `=0.8.4`) and `generic-array` (`crypto-common` pins `=0.14.7`).
    - A second version of a crate is no reason to hold an update back.
    - A major bump, or a minor one of a 0.x crate, can break the API: it goes to Pending issues
      (DEP-n), not in the same commit.
- Avoid deprecated crates, APIs and attributes: the build must have no `deprecated` warnings.
- Avoid code duplication, also between projects (see `libs/` in the root `CLAUDE.md`).

## Continuous integration

- Review the GitHub Actions workflows for efficiency and security, following the official GitHub
  Actions documentation; `zizmor .github/` must report no findings.

## Documentation and cleanup

- Update the documents with the current state of the work done in the session.
- Simplify the texts where possible.
- Check every external link in each document, so none points nowhere.
- Reorganize the sections of a document when its order no longer fits.
- Clean up what is no longer needed: local documents, test leftovers, objects, files and artifacts.

## Pending issues

None.

## Last check

2026-12-11 (trainsim; the other projects on 2026-12-04)
