# General Task Runner
#
# The hook, release and cleanup recipes come from the `common` submodule
# (MAPPS-452). Configure them with the variables below rather than by
# redefining a recipe; `just check-justfile` fails on a shadowed one. Run
# `git submodule update --init` in a fresh clone or the import will not resolve.

# Required: this file defines its own `default`, which collides with the imported one.
set allow-duplicate-recipes := true

# Names the cargo cache volumes the shared pre-commit uses (dev-mokosh-apps-cargo-*-$USER).
app := "mokosh-apps"

# No compose.dev.yml here, so the shared pre-commit/pre-push dispatch runs the
# checks in a bare `docker run`. The image matches oci-build/Dockerfile so
# `just pre-push` and the Forgejo `check.yml` job run a toolchain compatible
# with the rust-builder-glibc image the client is built against.
pre_commit_mode := "docker"
dev_image := "ghcr.io/niceguyit/rust-builder-glibc:v1.2.0-rust1.98.1-trixie"

# common's hook rework retired the compiling steps and the wasm pass from
# pre-push. The variables that drove them (pre_commit_prepare,
# pre_commit_prepare_fmt, clippy_args, pre_commit_compile, wasm_check,
# wasm_check_step, wasm_check_args, test_args) are no longer read; CI's
# check.yml invokes its own cargo steps. The SPEC ids tied to those
# variables are marked retired in docs/specification.md. pre-commit-guards
# stays as a standalone recipe (MAPPS-824): developers run it by hand.

# SPEC-1.11.1: package.json carries the same semver as the crate, so the release bumps both.
release_version_files := "package.json"

# compose.yml names the dev server's cargo target volume, which is outside the
# `dev-{{app}}-cargo-*` set dev-clean removes on its own.
dev_extra_volumes := "dev-mokosh-apps-target"

# MAPPS-1138: keeps the coverage the local guard had before it was replaced
# by the shared `check-em-dash` recipe. `tests` is left out: this repo has no
# tracked `tests/` root (tests live inline in `src/`), and the shared guard
# fails a configured path that matches no tracked file, unlike the old
# script. See MAPPS-1138's linked subtask for adding it back if that changes.
em_dash_paths := "src docs"
em_dash_en_dash := "true"

# check.yml pins the secrets-scan composite action by a 40-character commit
# SHA, which Nosey Parker's Generic Secret rule flags; the CI job already
# suppresses this exact finding via noseyparker_findings_exclude, so the
# local commit-msg hook's staged-content scan does the same.
secrets_noseyparker_findings_exclude := "5ea6a266e38a359ff88be14c9235d517260ad043"

# SPEC-1.8.13: shared recipes from the common submodule.
import 'common/common.just'

# List available recipes. Keep FIRST: just picks the default recipe by source order.
default:
    @just --list

# -- Checks ----------------------------------------------------------------------

# Umbrella check: runs every check-* recipe below (justfile, ci-parity, web,
# desktop, clippy, fmt, and the rest of the project's linting/consistency
# checks).
[group: 'check']
check: check-justfile check-ci-parity check-doc-links check-web check-desktop check-clippy check-fmt check-theme-tokens check-theme-storage-key check-scrollbars check-refresh-token-storage check-defined-colors check-runner-labels check-nu-interpolation check-cancel-routes check-auth-error-prose check-confirm-destructive check-delete-result check-class-omissions check-kit-adoption check-ellipsis-glyph check-em-dash check-empty-state check-status-banner check-no-demo-rows check-email-affordance check-dev-sso-scheme check-sort-keys check-per-page-cap check-types-pin check-prose-layer check-field-value-binding check-hooks-before-return check-admin-gate check-confirmed-toggle check-page-width check-fetch-error-logging check-loading-recipe check-company-id-copy check-card-headings check-config-docs check-develop-model

# MAPPS-682: clippy, not check, and `-D warnings`, so the browser target fails
# on a finding instead of printing it. Mirrors check-clippy and check.yml.
[doc("Lint the web/WASM build, failing on any warning (MAPPS-682).")]
[group: 'check']
check-web:
    cargo clippy --locked --all-targets --target wasm32-unknown-unknown -- -D warnings

# MAPPS-504: check the native desktop build. `--no-default-features` drops the
# `web` renderer so dioxus links the desktop renderer alone; `desktop` pulls in
# the `app` runtime gate itself (see Cargo.toml).
[group: 'check']
check-desktop:
    cargo check --locked --no-default-features --features desktop,multi-tenant

# MAPPS-259: fail on hardcoded neutral/brand color classes (use tokens). MAPPS-444: and on a red/green text class with no dark: pair. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-theme-tokens:
    bash scripts/check-theme-tokens.sh --self-test
    bash scripts/check-theme-tokens.sh

# MAPPS-659: the first-paint applier in assets/theme-init.js must read the same localStorage key src/hooks/theme.rs writes. It read `localStorage.theme` while the app wrote `mokosh_theme`, so an explicit theme choice lost the first frame on every load. --self-test first, so a guard that stopped guarding fails loudly.
[doc("Fail if the theme applier and the app name different localStorage keys (MAPPS-659).")]
[group: 'check']
check-theme-storage-key:
    bash scripts/check-theme-storage-key.sh --self-test
    bash scripts/check-theme-storage-key.sh

# MAPPS-970: auto-hiding scrollbars (ported from BUNYIP-848): scrollbar-width/-color only in the Firefox block, no painted track, no hidden bar, a 14px zone, and a 5-7 s SCROLLBAR_IDLE_MS. --self-test first, so a guard that stopped guarding fails loudly.
[doc("Fail if the auto-hiding scrollbar contract breaks (MAPPS-970).")]
[group: 'check']
check-scrollbars:
    bash scripts/check-scrollbars.sh --self-test
    bash scripts/check-scrollbars.sh

# MAPPS-917: the portal and contact refresh tokens must stay out of localStorage (sessionStorage only). --self-test first, so a guard that stopped guarding fails loudly.
[doc("Fail if a refresh token is written to localStorage (MAPPS-917).")]
[group: 'check']
check-refresh-token-storage:
    bash scripts/check-refresh-token-storage.sh --self-test
    bash scripts/check-refresh-token-storage.sh

# MAPPS-585: keep a shared form field's value on the `value:` attribute. As a textarea CHILD it is only the default value, so every toolbar transform died on the first keystroke. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-field-value-binding:
    bash scripts/check-field-value-binding.sh --self-test
    bash scripts/check-field-value-binding.sh

# MAPPS-624: the max-w-7xl cap lives on each AppShell route component in src/lib.rs, never back on the shell, so width stays a per-page choice. --self-test first, so a guard that stopped guarding fails loudly.
[doc("Fail if AppShell caps every page again, or a route declares no width (MAPPS-624).")]
[group: 'check']
check-page-width:
    bash scripts/check-page-width.sh --self-test
    bash scripts/check-page-width.sh

# MAPPS-1211: `SurfaceVisibility::StaffAdmin` only hides a tile from the hub. The route stays reachable, so a StaffAdmin page that never refuses shows a non-admin an editor they cannot save from. --self-test first, so a guard that stopped guarding fails loudly.
# SPEC-2.8.1: self-test first, then the real scan.
[doc("Fail if a StaffAdmin settings surface renders its page to a non-admin (MAPPS-1211).")]
[group: 'check']
check-admin-gate:
    bash scripts/check-admin-gate.sh --self-test
    bash scripts/check-admin-gate.sh

# MAPPS-1212: a click toggles a checkbox's DOM node whatever the vdom carries, and dioxus does not mark `checked` volatile, so a cancelled confirmation leaves the box showing a value nothing wrote. --self-test first, so a guard that stopped guarding fails loudly.
# SPEC-2.8.1: self-test first, then the real scan.
[doc("Fail if a checkbox that asks for confirmation renders only the server's answer (MAPPS-1212).")]
[group: 'check']
check-confirmed-toggle:
    bash scripts/check-confirmed-toggle.sh --self-test
    bash scripts/check-confirmed-toggle.sh

# MAPPS-602: a hook after an early return poisons the Dioxus runtime.
[doc("Fail if a component calls a hook after an early return (MAPPS-602).")]
[group: 'check']
check-hooks-before-return:
    bash scripts/check-hooks-before-return.sh --self-test
    bash scripts/check-hooks-before-return.sh

# MAPPS-695: an awaited fetch collapsed with `.ok()` threw the server's reason away at the statement that decides what the page renders, so a 401, a 500, a decode mismatch and an empty tenant all arrived as the same `None`. --self-test first, so a guard that stopped guarding fails loudly.
[doc("Fail if an awaited fetch drops its error instead of logging it first (MAPPS-695).")]
[group: 'check']
check-fetch-error-logging:
    bash scripts/check-fetch-error-logging.sh --self-test
    bash scripts/check-fetch-error-logging.sh

# MAPPS-967: a Card's heading comes from its `title` prop, never from an `h2`/`h3` in the body. Two heading styles coexisted across 22 cards, differing in size, weight and inset per page. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-card-headings:
    bash scripts/check-card-headings.sh --self-test
    bash scripts/check-card-headings.sh

# MAPPS-584: keep the Markdown corrections in a cascade layer that outranks @tailwindcss/typography. In `@layer components` they lost to the plugin and shipped inert. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-prose-layer:
    bash scripts/check-prose-layer.sh --self-test
    bash scripts/check-prose-layer.sh

# MAPPS-433: fail on colour classes input.css does not define (they render as nothing). MAPPS-437: --self-test first, so a guard that stopped guarding fails loudly instead of reporting clean.
[group: 'check']
check-defined-colors:
    bash scripts/check-defined-colors.sh --self-test
    bash scripts/check-defined-colors.sh

# MAPPS-398 / DEV-769: keep check.yml on the heavy runner label, no run-time package installs
[group: 'check']
check-runner-labels:
    bash scripts/check-runner-labels.sh --self-test
    bash scripts/check-runner-labels.sh

# MAPPS-680: a literal parenthesis inside a Nushell `$"..."` string is a subexpression, so `(MAPPS-421)` ran as an external command and killed the publish job after the image was already pushed. `nu --ide-check` parses it clean, because the failure is at run time. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-nu-interpolation:
    bash scripts/check-nu-interpolation.sh --self-test
    bash scripts/check-nu-interpolation.sh

# MAPPS-423: keep shared create/edit forms cancelling to the record, and keep the pointer-cursor base rule in input.css
[group: 'check']
check-cancel-routes:
    bash scripts/check-cancel-routes.sh

# MAPPS-432: keep /auth/callback classifying on the FlowError variant, not on error prose
[group: 'check']
check-auth-error-prose:
    bash scripts/check-auth-error-prose.sh

# MAPPS-436: keep every destructive mutation behind ConfirmDialog, never straight from a button onclick
[group: 'check']
check-confirm-destructive:
    bash scripts/check-confirm-destructive.sh --self-test
    bash scripts/check-confirm-destructive.sh

# MAPPS-574: keep a destructive delete reporting the server's refusal, never reducing it to .is_ok()
[group: 'check']
check-delete-result:
    bash scripts/check-delete-result.sh --self-test
    bash scripts/check-delete-result.sh

# MAPPS-446: keep headings declaring a weight, two-up form grids on sm:, and table name cells naming their colour token
[group: 'check']
check-class-omissions:
    bash scripts/check-class-omissions.sh

# MAPPS-440: keep the DaisyUI classes out, the auth shells on AuthLayout, and the file-input recipe in FileField. MAPPS-483: and every floating dropdown on the shared .dropdown-panel surface. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-kit-adoption:
    bash scripts/check-kit-adoption.sh --self-test
    bash scripts/check-kit-adoption.sh

# MAPPS-445: keep rendered text on the single ellipsis character (U+2026), never three ASCII periods. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-ellipsis-glyph:
    bash scripts/check-ellipsis-glyph.sh --self-test
    bash scripts/check-ellipsis-glyph.sh

# MAPPS-442: keep every settings list page on the rich three-part EmptyState (title, description, "New <thing>" button), never the bare-message mode. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-empty-state:
    bash scripts/check-empty-state.sh --self-test
    bash scripts/check-empty-state.sh

# MAPPS-439: keep every inline status banner on StatusBanner, and keep all four BannerTone recipes in components/error_banner.rs. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-status-banner:
    bash scripts/check-status-banner.sh --self-test
    bash scripts/check-status-banner.sh

# MAPPS-438: keep every list page rendering only rows the backend returned, never a seeded demo fallback. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-no-demo-rows:
    bash scripts/check-no-demo-rows.sh --self-test
    bash scripts/check-no-demo-rows.sh

# MAPPS-482: keep every action that makes the server email someone marked with MailIcon and offering EmailPreview. The path list is maintained by hand (see docs/email-actions.md). --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-email-affordance:
    bash scripts/check-email-affordance.sh --self-test
    bash scripts/check-email-affordance.sh

# MAPPS-530: keep every absolute URL in the TLS-routed dev-SSO overlay on https, so the SPA never fetches mixed content. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-dev-sso-scheme:
    bash scripts/check-dev-sso-scheme.sh --self-test
    bash scripts/check-dev-sso-scheme.sh

# MAPPS-650 / PMS-946: keep "Portal ID" from regressing back into the customer-facing contact-plane pages (David asked for "Company ID"). A shebang body, like check-justfile, so check.yml invokes it as `just check-company-id-copy` rather than duplicating the script path.
[group: 'check']
check-company-id-copy:
    #!/usr/bin/env bash
    set -euo pipefail
    scripts/check-company-id-copy.sh

# MAPPS-527: no page hardcodes a `?sort=` value; every fragment is a const in src/utils/sort_keys.rs that a test checks against the server's allow-list. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-sort-keys:
    bash scripts/check-sort-keys.sh --self-test
    bash scripts/check-sort-keys.sh

# MAPPS-528: no call site asks for a page at or above the server's per_page cap; whole-collection reads go through the paging helpers in src/hooks/fetch.rs. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-per-page-cap:
    bash scripts/check-per-page-cap.sh --self-test
    bash scripts/check-per-page-cap.sh

# MAPPS-789: a busy surface renders TableLoading/DetailSkeleton, never a
# hand-rolled "Loading" string. --self-test first, so a guard that stopped
# guarding fails loudly.
[group: 'check']
check-loading-recipe:
    bash scripts/check-loading-recipe.sh --self-test
    bash scripts/check-loading-recipe.sh

# MAPPS-545: every relative Markdown link resolves to a path that exists. MAPPS-540 took docs/ from 49 broken links to zero; all 49 came from a file move that left the links inside it one directory short, and a broken link fails silently - the reader lands on nothing and concludes the docs are abandoned. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-doc-links:
    bash scripts/check-doc-links.sh --self-test
    bash scripts/check-doc-links.sh

# MAPPS-534: `.forgejo/workflows/check.yml` says it mirrors this recipe, and it had drifted in four places with nothing able to notice. Fails if a command any recipe in the `check` list runs has no `run:` line in the workflow. Compares command lines, not recipe names, because two of those four drifts were steps present but invoked without their --self-test. --self-test first, so a guard that stopped guarding fails loudly.
[group: 'check']
check-ci-parity:
    bash scripts/check-ci-parity.sh --self-test
    bash scripts/check-ci-parity.sh

# SPEC-1.12.10: guards the develop branch model shape across check.yml, build-oci-image.yml, publish-docs.yml and types-pin-drift.yml. Fails a silent revert of the PR/push split or the image-publisher mode table. --self-test first.
[group: 'check']
check-develop-model:
    nu scripts/check-develop-model.nu --self-test
    nu scripts/check-develop-model.nu

# MAPPS-1027: fails if docs/configuration.md disagrees with config/variables.toml or with the actual `${MOKOSH_...}` reads in oci-build/entrypoint.sh. --self-test first, so a guard that stopped guarding fails loudly.
# SPEC-1.2.1: generated docs must derive from config/variables.toml, checked for drift here.
[group: 'check']
check-config-docs:
    nu scripts/config-docs.nu self-test
    nu scripts/config-docs.nu check

# MAPPS-1027: regenerate the "Recently added" and Required/Added-in columns in docs/configuration.md from config/variables.toml.
[group: 'docs']
config-docs:
    nu scripts/config-docs.nu generate

# MAPPS-1027: list every configuration change after <version> with its won't-start / feature-off level; --json for tooling.
[group: 'docs']
config-since version:
    nu scripts/config-docs.nu since {{version}}

# MAPPS-1027: emit release-notes-ready prose for one release.
[group: 'docs']
config-release-notes version:
    nu scripts/config-docs.nu release-notes {{version}}

# MAPPS-525: fail when a shared-DTO change on mokosh-server main would otherwise sit unnoticed behind a pin nobody advances. MAPPS-537 narrowed it to moves where crates/mokosh-types actually differs, so another repository merging anything at all no longer turns this red. Needs network. --self-test first, so a guard that stopped guarding fails loudly.
# SPEC-1.7.1, SPEC-1.5.9: pin-drift guard; --self-test runs before the real check.
[group: 'check']
check-types-pin:
    bash scripts/check-types-pin.sh --self-test
    bash scripts/check-types-pin.sh

# MAPPS-537: the pre-MAPPS-537 rule, where any lock move is a finding. What `types-pin-drift.yml` runs weekly, kept here so the catch-up distance can be read on demand. Not part of `just check`: it is deliberately allowed to be red.
# SPEC-1.8.11: the strict variant the weekly drift workflow runs.
[group: 'check']
check-types-pin-strict:
    bash scripts/check-types-pin.sh --self-test
    bash scripts/check-types-pin.sh --strict

# MAPPS-943: dev_image wrap of check-types-pin for pre-commit, since the host
# may have no cargo on PATH (containers-only toolchain rule). Mounts the same
# per-user cargo cache volumes the shared pre-commit-docker leg uses so the
# first `cargo update --package mokosh-types` is not cold.
[private]
[group: 'hooks']
check-types-pin-docker:
    #!/usr/bin/env nu
    let img = "{{ dev_image }}"
    if ($img | is-empty) {
        let red = (ansi red)
        let reset = (ansi reset)
        print $"($red)dev_image is unset($reset)"
        exit 1
    }
    let user = ($env.USER? | default "dev")
    let uid = (^id --user | str trim)
    let gid = (^id --group | str trim)
    let cache_mounts = [
        --volume $"dev-{{app}}-cargo-target-($user):/cargo-target"
        --volume $"dev-{{app}}-cargo-registry-($user):/usr/local/cargo/registry"
        --volume $"dev-{{app}}-cargo-git-($user):/usr/local/cargo/git"
    ]
    let mounts = [
        --volume $"($env.PWD):/build"
        --workdir /build
        --env CARGO_TARGET_DIR=/cargo-target
        --user $"($uid):($gid)"
    ] ++ $cache_mounts
    ^docker run --rm ...$cache_mounts $img chown -R $"($uid):($gid)" /cargo-target /usr/local/cargo/registry /usr/local/cargo/git
    ^docker run --rm ...$mounts $img bash scripts/check-types-pin.sh --self-test
    ^docker run --rm ...$mounts $img bash scripts/check-types-pin.sh

# Run clippy lints
[group: 'check']
check-clippy:
    cargo clippy --locked --all-targets -- -D warnings

# Check formatting
[group: 'check']
check-fmt:
    cargo fmt --all --check

# MAPPS-824: runs css-build, then `check`'s check-* dependency list on the
# host, minus the four cargo-driven members (check-clippy, check-fmt, check-web,
# check-desktop) that the hook pipeline's cargo legs already cover in-container
# (fmt on pre-commit; clippy, web and desktop on pre-push). css-build runs first
# because check-scrollbars and check-prose-layer read assets/styles.css, and a
# build left over from before a pull fails them on a correct tree (MAPPS-1026).
# Read off the `check:` line itself (the same technique check-ci-parity.sh uses) rather
# than a copy of the list, so a guard added to `check` and forgotten here
# cannot happen: this recipe can only drift stale, never incomplete. Wired in
# as `pre_commit_prepare`, which `pre_commit_prepare_fmt := ""` (MAPPS-1119)
# keeps off the fmt-only commit hook; it still runs on `just pre-push` and in
# the full `pre-commit` path.
[private]
[group: 'hooks']
pre-commit-guards:
    #!/usr/bin/env nu
    # `cargo_covered` names guards that invoke cargo. They are not run on the
    # host here because the host may have no toolchain (containers-only rule);
    # the cargo-driven ones (check-web, check-desktop, check-clippy, check-fmt)
    # are run inside dev_image by the common pre-commit-docker leg. The one
    # exception is check-types-pin, which is cargo-driven but not covered by
    # common.just: it runs via check-types-pin-docker below so a host without
    # cargo still exercises the guard (MAPPS-943).
    let cargo_covered = ["check-web" "check-desktop" "check-clippy" "check-fmt" "check-types-pin"]
    let deps_line = (open justfile | lines | where {|l| $l starts-with "check:" } | get 0)
    let guards = ($deps_line | str replace "check:" "" | split row " " | where {|r| $r starts-with "check-" } | where {|r| $r not-in $cargo_covered })
    print "\n[pre-commit] just css-build"
    ^just css-build
    for guard in $guards {
        print $"\n[pre-commit] just ($guard)"
        ^just $guard
    }
    # check-types-pin is cargo-driven, so run it in dev_image rather than on
    # the host, matching the posture of the other cargo guards.
    print "\n[pre-commit] just check-types-pin-docker"
    ^just check-types-pin-docker

# Install JS dependencies
# SPEC-1.11.2: installs the package.json development dependencies.
[private]
[group: 'hooks']
ensure-npm:
    @test -d node_modules || bun install

# Build Tailwind CSS once
# SPEC-1.3.4: same input and output files as the package.json scripts, unminified.
[group: 'css']
css-build: ensure-npm
    bun x @tailwindcss/cli --input input.css --output assets/styles.css

# Watch and rebuild Tailwind CSS on changes
[group: 'css']
css-watch: ensure-npm
    bun x @tailwindcss/cli --input input.css --output assets/styles.css --watch

# Start the dx dev server in Docker, bound to the host LAN IP
[group: 'dev']
dev:
    #!/usr/bin/env nu
    # Pick the first private (RFC1918) IPv4 on a physical/bridge interface.
    # Match common modern names too (ens3/enp* predictable names, wlan*)
    # instead of only eth0/br0. Bind only to a private LAN address, never a
    # public interface: br0 on this host is public, and binding dev services
    # to it exposed them to the internet (a sibling stack's postgres was
    # compromised by the PG_MEM botnet that way). Fall back to loopback with a
    # warning when no private address is present, so dx serve can never be
    # published on a public interface.
    let candidates = (sys net | where name =~ '^(en|eth|br|wlan)' | get ip | flatten | where protocol == 'ipv4' and loop == false)
    let private = ($candidates | where (($it.address | str starts-with '10.') or ($it.address =~ '^172\.(1[6-9]|2[0-9]|3[01])\.') or ($it.address | str starts-with '192.168.')))
    let host_ip = (if ($private | is-empty) { '127.0.0.1' } else { $private | get 0.address })
    if $host_ip == '127.0.0.1' {
        print 'WARNING: no private (RFC1918) LAN IPv4 found on an en*/eth*/br*/wlan* interface; binding dx serve to loopback (127.0.0.1) only.'
    }
    let uid = (^id --user | str trim)
    let gid = (^id --group | str trim)
    let user_name = (^whoami | str trim)
    print $"Binding dx serve to ($host_ip):4301 as ($user_name) \(uid ($uid):($gid)\)"
    with-env { HOST_IP: $host_ip, HOST_UID: $uid, HOST_GID: $gid, USER: $user_name } { docker compose up --build }

# Same as `just dev` but runs dx serve in --release mode. Slower rebuilds but
# necessary on hosts where dx's debug-mode post-processing chokes on the giant
# unstripped WASM (`Failed to write executable: No such file or directory`).
[group: 'dev']
dev-release:
    #!/usr/bin/env nu
    let candidates = (sys net | where name =~ '^(en|eth|br|wlan)' | get ip | flatten | where protocol == 'ipv4' and loop == false)
    let private = ($candidates | where (($it.address | str starts-with '10.') or ($it.address =~ '^172\.(1[6-9]|2[0-9]|3[01])\.') or ($it.address | str starts-with '192.168.')))
    let host_ip = (if ($private | is-empty) { '127.0.0.1' } else { $private | get 0.address })
    let uid = (^id --user | str trim)
    let gid = (^id --group | str trim)
    let user_name = (^whoami | str trim)
    print $"Binding dx serve --release to ($host_ip):4301 as ($user_name) \(uid ($uid):($gid)\)"
    with-env { HOST_IP: $host_ip, HOST_UID: $uid, HOST_GID: $gid, USER: $user_name, DX_SERVE_ARGS: "--release" } { docker compose up --build }

# Per-developer Traefik-routed instance for SSO testing.
#   App: https://{USER}-mokosh.a8n.run
# Run `just dev-sso` here AND in mokosh-server. The overlay requires
# MOKOSH_OIDC_CLIENT_ID set in .env (or the shell), which comes from
# `just register-dev-clients` in bunyip. The compose file fails loud
# if it's missing.
[doc("Start the SSO dev stack (Traefik-routed at *.a8n.run)")]
[group: 'dev']
dev-sso:
    #!/usr/bin/env nu
    let uid = (^id --user | str trim)
    let gid = (^id --group | str trim)
    let user_name = (^whoami | str trim)
    # The base compose.yml declares the per-developer private network
    # `dev-mokosh-private-${USER}` as `external: true`, so compose will
    # NOT create it. Ensure it exists (idempotent: docker network
    # inspect returns 0 when present, otherwise create).
    let net = $"dev-mokosh-private-($user_name)"
    if (do { ^docker network inspect $net } | complete | get exit_code) != 0 {
        ^docker network create $net out> /dev/null
    }
    # HOST_IP is referenced by the base compose.yml's port mapping; the
    # overlay !resets it but the variable still has to substitute, so
    # we set a harmless placeholder. --detach so the URL print runs.
    with-env { HOST_IP: "127.0.0.1", HOST_UID: $uid, HOST_GID: $gid, USER: $user_name } {
        docker compose --file compose.yml --file compose.dev-sso.yml up --build --detach
    }
    print ""
    print $"Mokosh client \(SPA\): https://($user_name)-mokosh.a8n.run"

# Stop everything this repo runs (both LAN-IP and SSO modes),
# regardless of which `just dev*` you started with. Volumes preserved.
# `--remove-orphans` cleans up the dx server container from either file
# layout. HOST_IP is set defensively so the base compose.yml's port
# substitution does not warn during teardown.
[doc("Stop the dev stack (LAN-IP and SSO modes). Volumes preserved.")]
[group: 'dev']
down:
    #!/usr/bin/env nu
    # Same external-network defensiveness as `dev-sso`: compose refuses
    # to even validate the file if the declared external network is
    # missing.
    let user_name = (^whoami | str trim)
    let net = $"dev-mokosh-private-($user_name)"
    if (do { ^docker network inspect $net } | complete | get exit_code) != 0 {
        ^docker network create $net out> /dev/null
    }
    # MOKOSH_OIDC_CLIENT_ID is a `${...:?}` required var in compose.dev-sso.yml;
    # supply a harmless placeholder so teardown interpolates even before it is set in .env.
    with-env { HOST_IP: "127.0.0.1", USER: $user_name, MOKOSH_OIDC_CLIENT_ID: "teardown-placeholder" } {
        docker compose --file compose.yml --file compose.dev-sso.yml down --remove-orphans
    }

# Bring the SSO dev stack down and back up. Useful after pulling a
# code change or editing compose env vars: `down` waits for containers
# to fully terminate before `dev-sso` starts the fresh ones, so the
# rebuild picks up the new state. `down` is synchronous (docker
# compose down blocks until removal completes) and `dev-sso` uses
# `--detach`, so this returns once the new stack is up.
[doc("Stop the dev stack and start dev-sso fresh.")]
[group: 'dev']
restart: down dev-sso

# Format code
[group: 'format']
fmt:
    cargo fmt --all

# Run tests
[group: 'test']
test:
    cargo test

# Build release WASM bundle. PMS-884: `--features web` because dx substitutes
# its own feature list for this crate's defaults; without a renderer feature
# the bundle builds and then panics on launch.
# SPEC-1.8.1: regenerate the stylesheet, then build with the web feature explicit.
[group: 'build']
build: css-build
    dx build --release --features web

# MAPPS-504: run the desktop app against a local build.
[group: 'dev']
desktop-run: css-build
    dx serve --platform desktop --no-default-features --features desktop,multi-tenant

# MAPPS-504: build the desktop binary without launching it.
[group: 'build']
desktop-build: css-build
    dx build --platform desktop --no-default-features --features desktop,multi-tenant

# MAPPS-504: produce an installable desktop bundle for this platform.
[group: 'build']
desktop-bundle: css-build
    dx bundle --release --platform desktop --no-default-features --features desktop,multi-tenant

# MAPPS-477: prove a no-JS link-preview crawler receives the og:/twitter: tags. Runs the real entrypoint + Caddyfile in a container and fetches it with curl, so it needs docker and is not part of `just check` (which compiles on a runner with no docker), like check-docker below.
[group: 'check']
check-link-preview:
    bash scripts/check-link-preview.sh --self-test
    bash scripts/check-link-preview.sh

# MAPPS-814: prove the served CSP names the SPA's own `msp.<tld>`-derived API/OIDC origin when no MOKOSH_API_BASE/MOKOSH_OIDC_ISSUER is set, and that an operator's explicit origin still wins. Runs the real entrypoint + Caddyfile in a container, so it needs docker and is not part of `just check`, like check-link-preview above.
[group: 'check']
check-csp-host-derived-origin:
    bash scripts/check-csp-host-derived-origin.sh

# MAPPS-963: prove the image boots and serves the runtime-config shim as `appuser` and as a `--user 10000:10000` override, and that an unwritable runtime dir exits non-zero at start. Runs the real entrypoint + Caddyfile in a container, so it needs docker and is not part of `just check`, like check-link-preview above.
[group: 'check']
check-oci-runtime:
    bash scripts/check-oci-runtime.sh --self-test
    bash scripts/check-oci-runtime.sh

# SPEC-1.8.6: build oci-build/Dockerfile with buildx from the repository root.
# Build OCI image for validation
[group: 'check']
check-docker:
    docker buildx build --tag mokosh-apps:check --file oci-build/Dockerfile .

# Build OCI image
[group: 'build']
build-docker:
    docker buildx build --tag mokosh-apps:local --file oci-build/Dockerfile .

# Aggregate sweep recipe set. Mirrors the documented
# aggregate/psa-sweep-YYYYMMDD workflow: branch off the default, merge each
# bundled PR's head, resolve conflicts by hand, push, open the aggregate PR.
# `aggregate_gate` is the per-repo final sanity check; the aggregate PR's own
# CI validates the full combination.
aggregate_base := "develop"
aggregate_gate := "check-fmt"

# Idempotent: switches to the branch when it already exists locally. Refuses
# to run if the working tree is dirty.
# Create or resume today's aggregate branch off origin/<aggregate_base>.
[group: 'sweep']
psa-sweep-start:
    #!/usr/bin/env nu
    if (git status --porcelain | str trim) != "" {
        print --stderr "working tree is dirty; commit or stash before starting an aggregate"
        exit 1
    }
    let base = "{{aggregate_base}}"
    let today = (date now | format date '%Y%m%d')
    let branch = $"aggregate/psa-sweep-($today)"
    git fetch origin --prune
    let exists = (do { ^git show-ref --verify --quiet $"refs/heads/($branch)" } | complete | get exit_code) == 0
    if $exists {
        git switch $branch
    } else {
        git switch -c $branch $"origin/($base)"
    }
    print $"aggregate branch ready: ($branch) \(off origin/($base)\)"

# On conflict, leaves the merge in progress so the user can resolve by hand;
# the known conflict patterns are documented in the body of the most recent
# aggregate PR.
# Merge a bundled PR's head branch into the current aggregate.
[group: 'sweep']
psa-sweep-merge PR:
    #!/usr/bin/env nu
    let pr = "{{PR}}"
    let view = (do { ^fj --host dev.a8n.run pr view $pr --json } | complete)
    if $view.exit_code != 0 {
        print --stderr $"fj pr view ($pr) failed: ($view.stderr)"
        exit 1
    }
    let head = ($view.stdout | from json | get head_ref)
    git fetch origin $"($head):refs/remotes/origin/($head)"
    let branch = (git branch --show-current)
    let subject = $"Merge ($head) \(aggregate ($branch | str replace 'aggregate/psa-sweep-' ''))"
    let m = (do { ^git merge --no-ff --no-edit -m $subject $"origin/($head)" } | complete)
    if $m.exit_code != 0 {
        print --stderr $"conflict merging #($pr) \(($head)\). Resolve by hand, then run `git commit` and continue with the next PR or `just psa-sweep-finish`."
        print --stderr "Known conflict patterns are documented in the body of the most recent aggregate PR."
        exit 1
    }
    print $"merged #($pr) \(($head)\)"

# BUNDLED and SKIPPED are comma-separated PR numbers. The body goes through
# --body-file so long lines are not re-wrapped.
# Run the per-repo gate, push the aggregate branch, and open the aggregate PR.
[group: 'sweep']
psa-sweep-finish BUNDLED SKIPPED="":
    #!/usr/bin/env nu
    let branch = (git branch --show-current)
    if not ($branch | str starts-with "aggregate/psa-sweep-") {
        print --stderr $"not on an aggregate branch \(currently ($branch)\)"
        exit 1
    }
    just {{aggregate_gate}}
    let bundled = ("{{BUNDLED}}" | split row "," | each { |n| $n | str trim } | where { |n| $n != "" })
    let skipped = ("{{SKIPPED}}" | split row "," | each { |n| $n | str trim } | where { |n| $n != "" })
    if ($bundled | is-empty) {
        print --stderr "psa-sweep-finish needs at least one PR number in BUNDLED"
        exit 1
    }
    git push --set-upstream origin $branch
    let date = ($branch | str replace 'aggregate/psa-sweep-' '')
    let bundled_lines = ($bundled | each { |n| $"- #($n)" } | str join (char newline))
    let skipped_section = if ($skipped | is-empty) { "" } else {
        let lines = ($skipped | each { |n| $"- #($n)" } | str join (char newline))
        $"(char newline)(char newline)## Skipped PRs(char newline)(char newline)($lines)"
    }
    let count = ($bundled | length)
    let body = $"## Summary(char newline)(char newline)Aggregate PR bundling ($count) mokosh-apps PRs so they land into {{aggregate_base}} as one merge.(char newline)(char newline)## Bundled PRs(char newline)(char newline)($bundled_lines)($skipped_section)(char newline)(char newline)## Verification(char newline)(char newline)`just {{aggregate_gate}}` passes on the aggregate. Individual PR CI already proved each piece green on its own; the aggregate's own CI validates the combination.(char newline)(char newline)🤖 Generated with [Claude Code](https://claude.com/claude-code)(char newline)"
    let body_file = (mktemp --tmpdir --suffix .md | str trim)
    $body | save --force $body_file
    let title = $"chore: mokosh-apps aggregate ($date) \(($count) PRs\)"
    fj --host dev.a8n.run pr create $title --body-file $body_file
    print $"aggregate PR opened for ($branch)"

