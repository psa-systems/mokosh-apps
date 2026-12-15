#!/usr/bin/env bash
# CI-parity guard.
#
# `.forgejo/workflows/check.yml` says it "Mirrors the local `just check` +
# `just test` recipes". It had drifted from `just check` in four places, and
# nothing in the repo could tell:
#
#   - check-email-affordance was absent entirely;
#   - check-desktop was absent, so CI had never once compiled the desktop
#     feature combination;
#   - check-kit-adoption and check-theme-tokens ran without their --self-test,
#     dropping "so a guard that stopped guarding fails loudly" in the one place
#     that is the enforcement boundary.
#
# All four accumulated while every sibling guard was added correctly, so the
# cause is not carelessness a reminder fixes: adding a guard means remembering
# two files, and the workflow is 170-odd lines of hand-maintained steps.
#
# This compares COMMAND LINES, not recipe names. A name comparison cannot see
# the third and fourth cases, where the recipe is present in CI but invoked
# differently, and half of what was wrong here was exactly that.
#
# What fails: a command line in a `just check` recipe that appears in no `run:`
# block of check.yml and in no `run:` block of a `common` action check.yml calls.
# What passes: every one of them appears in one of those places.
#
# Not in scope: `just test`, and recipes outside the `check` dependency list.
# Steps CI runs that no recipe asks for are fine and are not reported - CI does
# checkout, caching and a CSS stub that a local run has no need of.
#
# SPEC-2.1.1: invocable with no arguments, checking this repository's own
# justfile/workflow pair.
# SPEC-2.7.4: integrates justfile with check.yml, requiring the latter to run
# every command line the former's check: recipe depends on.
# SPEC-2.8.2: this is the mechanical enforcement that check.yml runs every
# command the check: recipe deps run.
# SPEC-2.6.4: compares command text only, never the order checks run in.
# Usage: check-ci-parity.sh [--self-test | --compare JUSTFILE WORKFLOW]
#   No argument checks this repository's own pair.
#   `--compare` is the pure comparison, split out so `--self-test` can prove
#   offline that the guard still catches a dropped command and still accepts a
#   complete workflow. A parity guard that quietly matches nothing reports
#   clean forever, which is the failure mode this file exists to prevent.
#   SPEC-2.1.3: this is that --self-test mode.
set -u
cd "$(dirname "$0")/.." || exit 2

# SPEC-2.2.3: treats the check: recipe's check-*-named dependencies as the
# authoritative set of checks that must run in check.yml.
# The recipes `just check` depends on, read off its dependency line.
check_recipes() {
  awk '
    /^check:/ {
      sub(/^check:/, "")
      n = split($0, parts, " ")
      for (i = 1; i <= n; i++) {
        if (parts[i] ~ /^check-/) print parts[i]
      }
      exit
    }
  ' "$1"
}

# Every command line in a recipe body: the indented lines between the recipe
# header and the next unindented line, minus comments and blanks. A body
# opening with a shebang (`#!/usr/bin/env nu`, etc.) is a script, not a
# sequence of shell commands, so its lines cannot be matched against
# `workflow`'s `run:` blocks one for one; what CI must run instead is the
# recipe itself, so this reports a single synthetic `just <recipe>` command.
# A body with no shebang can still be unmatchable: a line using `{{ }}`
# interpolation (e.g. a recipe imported from `common.just` like
# `check-em-dash`) only renders to a real command when `just` runs it, so it
# gets the same `just <recipe>` treatment.
# SPEC-2.2.3: resolves command lines from the root justfile, falling back to
# a synthetic `just <recipe>` line for a shebang-script recipe it cannot
# statically resolve line by line.
recipe_commands_in() {
  local file="$1" recipe="$2" first out
  first=$(awk -v recipe="$recipe" '
    $0 == recipe ":" { found = 1; next }
    found && /^[ \t]*$/ { next }
    found { sub(/^[ \t]+/, ""); print; exit }
  ' "$file")
  if [ "${first#\#!}" != "$first" ]; then
    printf 'just %s\n' "$recipe"
    return
  fi
  out=$(awk -v recipe="$recipe" '
    $0 == recipe ":" { found = 1; next }
    found && /^[^ \t]/ { exit }
    found && /^[ \t]*#/ { next }
    found && /^[ \t]*$/ { next }
    found {
      sub(/^[ \t]+/, "")
      print
    }
  ' "$file")
  # SPEC-2.2.3: also falls back to the synthetic `just <recipe>` line when a
  # recipe's body contains `{{` interpolation it cannot statically resolve.
  case "$out" in
    *'{{'*) printf 'just %s\n' "$recipe"; return ;;
  esac
  printf '%s\n' "$out"
}

# Same, but falls back to the files the justfile imports (one level:
# common.just does not nest further) when the recipe is not defined locally.
# check-justfile is common-owned and lives in common.just, not the root
# justfile, so a recipe search scoped to the root file alone would report it
# missing and fail the guard on every repo that depends on it.
# SPEC-2.2.3: resolves a recipe from one level of the justfile's import
# files when it is not defined locally.
recipe_commands() {
  local justfile="$1" recipe="$2" dir imp out
  out=$(recipe_commands_in "$justfile" "$recipe")
  if [ -n "$out" ]; then
    printf '%s\n' "$out"
    return
  fi
  dir=$(dirname "$justfile")
  for imp in $(grep "^import " "$justfile" 2>/dev/null | sed "s/^import '\(.*\)'/\1/"); do
    out=$(recipe_commands_in "$dir/$imp" "$recipe")
    if [ -n "$out" ]; then
      printf '%s\n' "$out"
      return
    fi
  done
}

# The `common` actions a workflow calls, one per line, then the inputs it
# passes: `ACTION <name>` followed by `INPUT <key> <value>` lines.
# SPEC-2.2.3: a command a `common` action runs counts as run by check.yml.
called_actions() {
  awk '
    function indent(s) { match(s, /^ */); return RLENGTH }
    {
      ind = indent($0)
      if (in_with && $0 !~ /^[ ]*$/ && ind <= with_ind) in_with = 0
      if ($0 ~ /uses:[ ]*[^ ]*\/\.forgejo\/actions\/[a-z0-9-]+@/) {
        name = $0
        sub(/^.*\/\.forgejo\/actions\//, "", name)
        sub(/@.*$/, "", name)
        print "ACTION " name
        uses_ind = ind
        if ($0 ~ /^[ ]*- /) uses_ind = ind + 2
        next
      }
      if (uses_ind >= 0 && $0 ~ /^[ ]*with:[ ]*$/ && ind == uses_ind) {
        in_with = 1; with_ind = ind; next
      }
      if (in_with && $0 !~ /^[ ]*#/ && $0 ~ /^[ ]*[A-Za-z0-9_-]+:/) {
        key = $0; sub(/^[ ]*/, "", key); val = key
        sub(/:.*$/, "", key); sub(/^[^:]*:[ ]*/, "", val)
        gsub(/^["\x27]|["\x27]$/, "", val)
        print "INPUT " key " " val
      }
    }
    BEGIN { uses_ind = -1 }
  ' "$1"
}

# The `run:` bodies of one action file, with each `${NAME}` an input feeds
# through `env:` replaced by the value the workflow passes or the default.
# $1 action file, $2 file of `INPUT <key> <value>` lines for this action.
render_action_runs() {
  local action="$1" inputs="$2" runs name key value
  runs=$(awk '
    function indent(s) { match(s, /^ */); return RLENGTH }
    {
      ind = indent($0)
      if (inblock) {
        if ($0 ~ /^[ ]*$/) { print; next }
        if (ind > blockind) { print; next }
        inblock = 0
      }
      if ($0 ~ /^[ ]*(- )?run:/) {
        rest = $0; sub(/^[ ]*(- )?run:[ ]*/, "", rest)
        if (rest ~ /^[|>]/) { inblock = 1; blockind = ind; next }
        print rest
      }
    }
  ' "$action")
  while read -r name key; do
    [ -n "$name" ] || continue
    value=$(awk -v k="$key" '$1 == "INPUT" && $2 == k { $1 = ""; $2 = ""; sub(/^  /, ""); print; found = 1; exit }' "$inputs")
    if [ -z "$value" ]; then
      value=$(awk -v k="$key" '
        /^inputs:/ { in_inputs = 1; next }
        in_inputs && /^[^ #]/ { in_inputs = 0 }
        in_inputs && $0 ~ "^  " k ":" { cur = 1; next }
        in_inputs && /^  [A-Za-z0-9_-]+:/ { cur = 0 }
        in_inputs && cur && /^    default:/ {
          v = $0; sub(/^    default:[ ]*/, "", v); gsub(/^["\x27]|["\x27]$/, "", v); print v; exit
        }
      ' "$action")
    fi
    runs=${runs//\$\{$name\}/$value}
  done < <(grep -oE '[A-Z_]+: \$\{\{ inputs\.[A-Za-z0-9_-]+ \}\}' "$action" | sed -E 's/^([A-Z_]+): \$\{\{ inputs\.([A-Za-z0-9_-]+) \}\}$/\1 \2/')
  printf '%s\n' "$runs"
}

# Everything check.yml runs: its own text plus the rendered `run:` bodies of
# the `common` actions it calls, read from the `common` directory two levels
# above the workflow file (the submodule). A called action that cannot be read
# is the guard's own precondition failing, never a pass.
# SPEC-2.2.3, SPEC-2.5.22
workflow_haystack() {
  local workflow="$1" root line action="" inputs file hay
  root="$(dirname "$workflow")/../../common"
  inputs=$(mktemp) || return 2
  hay=$(cat "$workflow")
  flush() {
    [ -n "$action" ] || return 0
    file="$root/.forgejo/actions/$action/action.yml"
    if [ ! -f "$file" ]; then
      echo "CI-parity guard: FAIL (called action $action has no file at $file)" >&2
      echo "Run 'git submodule update --init common'; an unreadable action is not a pass." >&2
      rm -f "$inputs"
      return 2
    fi
    hay="$hay"$'\n'"$(render_action_runs "$file" "$inputs")"
    : > "$inputs"
  }
  while IFS= read -r line; do
    case "$line" in
      "ACTION "*)
        flush || return 2
        action=${line#ACTION } ;;
      "INPUT "*) printf '%s\n' "$line" >> "$inputs" ;;
    esac
  done < <(called_actions "$workflow")
  flush || return 2
  rm -f "$inputs"
  printf '%s\n' "$hay"
}

compare() {
  local justfile="$1" workflow="$2" recipes missing=0 total=0 hay

  for f in "$justfile" "$workflow"; do
    if [ ! -f "$f" ]; then
      echo "CI-parity guard: FAIL (no such file: $f)"
      return 2
    fi
  done

  # SPEC-2.5.22: exit 2, not 1, if the justfile's check: dependency line
  # cannot be parsed - that is the guard's own precondition failing.
  hay=$(workflow_haystack "$workflow") || return 2
  recipes=$(check_recipes "$justfile")
  if [ -z "$recipes" ]; then
    echo "CI-parity guard: FAIL (no 'check:' recipe with check-* dependencies in $justfile)"
    echo "The guard could not read what it is meant to compare, which is not a pass."
    return 2
  fi

  for recipe in $recipes; do
    local commands
    commands=$(recipe_commands "$justfile" "$recipe")
    # SPEC-2.5.22: exit 2, not 1, if a named recipe's commands cannot be
    # parsed.
    if [ -z "$commands" ]; then
      echo "CI-parity guard: FAIL (recipe $recipe has no commands in $justfile)"
      echo "Either the recipe is missing or this guard has stopped parsing the justfile."
      return 2
    fi
    while IFS= read -r cmd; do
      total=$((total + 1))
      # SPEC-2.5.22: fail if a command line belonging to a check: dependency
      # does not appear verbatim anywhere in check.yml, naming the missing
      # recipe and command.
      if ! printf '%s\n' "$hay" | grep -qF -- "$cmd"; then
        if [ "$missing" -eq 0 ]; then
          echo "CI-parity guard: FAIL ($workflow does not run everything 'just check' runs)"
        fi
        missing=$((missing + 1))
        echo "  [$recipe] $cmd"
      fi
    done <<< "$commands"
  done

  if [ "$missing" -gt 0 ]; then
    echo "Add a step to $workflow running each line above. CI is the enforcement"
    echo "boundary; a check that only runs locally is opt-in."
    return 1
  fi

  echo "CI-parity guard: clean ($total command(s) across $(printf '%s\n' "$recipes" | wc -l | tr -d ' ') recipes, all present in $workflow)"
  return 0
}

case "${1:-}" in
  --compare)
    if [ $# -ne 3 ]; then
      echo "CI-parity guard: FAIL (--compare needs JUSTFILE and WORKFLOW)"
      exit 2
    fi
    compare "$2" "$3"
    exit $?
    ;;
  --self-test)
    fixtures=$(mktemp -d) || exit 2
    trap 'rm -rf "$fixtures"' EXIT
    status=0

    cat > "$fixtures/justfile" <<'EOF'
[group: 'check']
check: check-alpha check-beta

# A comment inside the body, which is not a command.
[group: 'check']
check-alpha:
    bash scripts/check-alpha.sh --self-test
    bash scripts/check-alpha.sh

check-beta:
    cargo check --features desktop
EOF

    cat > "$fixtures/complete.yml" <<'EOF'
      - name: Alpha guard
        run: |
          bash scripts/check-alpha.sh --self-test
          bash scripts/check-alpha.sh
      - name: Beta
        run: cargo check --features desktop
EOF

    # The real shape of the drift this guards: the guard is there, its self-test
    # is not.
    cat > "$fixtures/no-selftest.yml" <<'EOF'
      - name: Alpha guard
        run: bash scripts/check-alpha.sh
      - name: Beta
        run: cargo check --features desktop
EOF

    cat > "$fixtures/missing.yml" <<'EOF'
      - name: Alpha guard
        run: |
          bash scripts/check-alpha.sh --self-test
          bash scripts/check-alpha.sh
EOF

    printf 'not-a-justfile:\n' > "$fixtures/empty.justfile"

    # check-justfile's real shape: a shebang-script recipe defined in an
    # imported file, not the root justfile.
    cat > "$fixtures/imported.just" <<'EOF'
check-gamma:
    #!/usr/bin/env nu
    let x = 1
    print $x
EOF

    cat > "$fixtures/import.justfile" <<'EOF'
import 'imported.just'

[group: 'check']
check: check-gamma
EOF

    cat > "$fixtures/imported-complete.yml" <<'EOF'
      - name: Gamma guard
        run: just check-gamma
EOF

    cat > "$fixtures/imported-missing.yml" <<'EOF'
      - name: Nothing relevant
        run: echo hi
EOF

    # check-em-dash's real shape: a single-line, non-shebang recipe that
    # uses `{{ }}` interpolation, so it also needs the `just <recipe>` match.
    cat > "$fixtures/interp.just" <<'EOF'
check-delta:
    nu "{{ source_directory() / "scripts" / "check-delta.nu" }}" "{{ delta_arg }}"
EOF

    cat > "$fixtures/interp.justfile" <<'EOF'
import 'interp.just'

[group: 'check']
check: check-delta
EOF

    cat > "$fixtures/interp-complete.yml" <<'EOF'
      - name: Delta guard
        run: just check-delta
EOF

    cat > "$fixtures/interp-missing.yml" <<'EOF'
      - name: Nothing relevant
        run: echo hi
EOF

    # A command run by a `common` action the workflow calls: the action holds the
    # `cargo clippy` line, fed by an env var from the `clippy_args` input.
    tree="$fixtures/tree"
    mkdir -p "$tree/.forgejo/workflows" "$tree/common/.forgejo/actions/check-x"
    cat > "$tree/common/.forgejo/actions/check-x/action.yml" <<'EOF'
name: X
inputs:
  clippy_args:
    default: "--all-targets"
runs:
  using: composite
  steps:
    - name: Clippy
      shell: bash
      env:
        CLIPPY_ARGS: ${{ inputs.clippy_args }}
      run: cargo clippy ${CLIPPY_ARGS} -- --deny warnings
EOF
    cat > "$tree/justfile" <<'EOF'
[group: 'check']
check: check-lint

check-lint:
    cargo clippy --locked --all-targets -- --deny warnings
EOF
    cat > "$tree/.forgejo/workflows/via-action.yml" <<'EOF'
      - name: Lint
        uses: https://example.com/org/common/.forgejo/actions/check-x@0000000000000000000000000000000000000000 # main
        with:
          clippy_args: "--locked --all-targets"
EOF
    cat > "$tree/.forgejo/workflows/wrong-input.yml" <<'EOF'
      - name: Lint
        uses: https://example.com/org/common/.forgejo/actions/check-x@0000000000000000000000000000000000000000 # main
        with:
          clippy_args: "--all-targets"
EOF
    cat > "$tree/.forgejo/workflows/no-action-file.yml" <<'EOF'
      - name: Lint
        uses: https://example.com/org/common/.forgejo/actions/check-y@0000000000000000000000000000000000000000 # main
EOF

    out=$("$0" --compare "$fixtures/justfile" "$fixtures/complete.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (a complete workflow was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a workflow running everything passes"
    fi

    out=$("$0" --compare "$fixtures/justfile" "$fixtures/missing.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (a dropped recipe did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q 'cargo check --features desktop'; then
      echo "self-test: FAIL (the failure did not name the missing command)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a dropped recipe fails the guard and names the command"
    fi

    out=$("$0" --compare "$fixtures/justfile" "$fixtures/no-selftest.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (a dropped --self-test did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q -- '--self-test'; then
      echo "self-test: FAIL (the failure did not name the dropped --self-test)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a recipe run without its --self-test fails the guard"
    fi

    out=$("$0" --compare "$fixtures/empty.justfile" "$fixtures/complete.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 2 ]; then
      echo "self-test: FAIL (an unparseable justfile did not error, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: an unparseable justfile is an error, not a pass"
    fi

    out=$("$0" --compare "$fixtures/import.justfile" "$fixtures/imported-complete.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (a shebang recipe defined in an imported file was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a shebang recipe in an imported file matches 'just <recipe>'"
    fi

    out=$("$0" --compare "$fixtures/import.justfile" "$fixtures/imported-missing.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (a missing 'just check-gamma' step did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q 'just check-gamma'; then
      echo "self-test: FAIL (the failure did not name the missing 'just check-gamma')"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a dropped 'just check-gamma' step fails the guard and names it"
    fi

    out=$("$0" --compare "$fixtures/interp.justfile" "$fixtures/interp-complete.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (a non-shebang recipe using {{ }} interpolation was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a non-shebang recipe using {{ }} interpolation matches 'just <recipe>'"
    fi

    out=$("$0" --compare "$fixtures/interp.justfile" "$fixtures/interp-missing.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (a missing 'just check-delta' step did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q 'just check-delta'; then
      echo "self-test: FAIL (the failure did not name the missing 'just check-delta')"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a dropped 'just check-delta' step fails the guard and names it"
    fi

    out=$("$0" --compare "$tree/justfile" "$tree/.forgejo/workflows/via-action.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (a command run by a called common action was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a command run by a called common action, with the workflow's input, passes"
    fi

    out=$("$0" --compare "$tree/justfile" "$tree/.forgejo/workflows/wrong-input.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (an action rendered with a different input did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q 'cargo clippy --locked --all-targets'; then
      echo "self-test: FAIL (the failure did not name the missing clippy command)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a called action that renders a different command fails the guard and names it"
    fi

    out=$("$0" --compare "$tree/justfile" "$tree/.forgejo/workflows/no-action-file.yml" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 2 ]; then
      echo "self-test: FAIL (an unreadable called action did not error, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a called action with no file is an error, not a pass"
    fi

    [ "$status" -eq 0 ] && echo "CI-parity guard self-test: clean"
    exit "$status"
    ;;
  "")
    ;;
  *)
    echo "CI-parity guard: FAIL (unknown argument: $1)"
    exit 2
    ;;
esac

compare justfile .forgejo/workflows/check.yml
exit $?
