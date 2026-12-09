# Contributing to mokosh-apps

mokosh-apps follows the PSA Systems engineering standard for branching, CI, and releases. Read it before opening your first PR:

**[PSA-A-7: Engineering standard - gitflow branch model and tiered CI](https://niceguyit.myjetbrains.com/youtrack/articles/PSA-A-7)**

## The short version

- **Branch off `develop`** and open your PR **into `develop`**. `develop` is the default / integration branch; `main` is the release branch. Both are protected, so there are no direct pushes - everything lands through a PR.
- Your PR runs a **fast check** that skips the heavy build on docs/config-only changes, plus a secret scan. The **full build and test suite** runs when `develop` is promoted to `main`, not on every PR.
- **Dependency updates** arrive as Renovate PRs against `develop`.
- **Releases** are a `develop` to `main` PR: it runs the full suite as the gate, then tags the release and builds the image.

See PSA-A-7 for the full job breakdown, the exact branch-protection settings, the dependency-scan policy, the new-repo adoption checklist, and the gotchas.
