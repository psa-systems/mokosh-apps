# Contributing to mokosh-apps

mokosh-apps follows the PSA Systems engineering standard for branching, CI, and releases. Read [the develop branch model](docs/specification.md#112-develop-branch-model) before opening your first PR.

## The short version

- **Branch off `develop`** and open your PR **into `develop`**. `develop` is the default / integration branch; `main` is the release branch. Both are protected, so there are no direct pushes - everything lands through a PR.
- Your PR into `develop` runs formatting, dependency and secret scans, and the guard checks, every time. The **full build and test suite** (fmt + clippy + wasm + desktop + tests) runs once, on the `develop` to `main` promotion PR, not on a per-PR content check.
- **Dependency updates** arrive as Renovate PRs against `develop`.
- **Releases** are a `develop` to `main` PR: it runs the full suite as the gate, then tags the release and builds the image.

See [specification section 1.12](docs/specification.md#112-develop-branch-model) for the full job breakdown.
