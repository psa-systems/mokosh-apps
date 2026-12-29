#!/usr/bin/env bash
# Guard: the `#panic-overlay` card in index.html paints only after a crash.
#
# The card is declared outside the Dioxus tree so a wasm panic can still
# reveal it, with the `hidden` attribute set and an inline style. If that
# inline style carries a `display:` declaration that paints the card (any
# value other than `none`), `[hidden]`'s browser default rule loses to
# specificity and the overlay covers the start page on every load until
# the stylesheet arrives, and forever if the stylesheet fails to load.
#
# The invariant: the opening `<div id="panic-overlay"` tag starts with
# `hidden`, its inline `style=` attribute is present (fallback styling
# the crash hook relies on when styles.css is missing), and that style's
# `display:` declaration is exactly `display:none`. The crash hook in
# src/platform/panic_hook.rs then flips it to `display:flex` when it
# removes `hidden`.
#
# Usage: check-panic-overlay-hidden.sh [--self-test | --check FILE]
#   No argument checks this repository's own index.html.
#   `--check` is the pure check, split out so `--self-test` can prove
#   offline that each violation shape still fails the guard.
set -u
cd "$(dirname "$0")/.." || exit 2

INDEX_FILE='index.html'

# Print the inline `style="..."` attribute value of the panic-overlay
# opening tag, or nothing if it is missing. awk reads the file in one
# pass and tracks whether it is inside the `<div id="panic-overlay"`
# opening tag (the one whose close bracket is on the style line).
extract_style() {
  awk '
    /<div id="panic-overlay"/ { inside = 1 }
    inside && match($0, /style="[^"]*"/) {
      print substr($0, RSTART + 7, RLENGTH - 8)
      exit
    }
    inside && /^[^>]*>[[:space:]]*$/ && !match($0, /style=/) { exit }
  ' "$1"
}

# True when the opening `<div id="panic-overlay"` tag carries the
# `hidden` attribute before its closing `>`. awk collects the opening
# tag across its multiple lines, stops at the first `>` that does not
# look like an unescaped attribute character, and greps for `hidden`
# as a whole word.
has_hidden_attr() {
  awk '
    /<div id="panic-overlay"/ { collecting = 1 }
    collecting {
      buf = buf " " $0
      if (index($0, ">") > 0) {
        exit
      }
    }
    END {
      if (match(buf, /[[:space:]]hidden[[:space:]>]/) > 0) {
        exit 0
      }
      exit 1
    }
  ' "$1"
}

check() {
  local file="$1" style display fail=0

  if [ ! -f "$file" ]; then
    echo "panic-overlay guard: FAIL (no such file: $file)"
    return 2
  fi

  if ! has_hidden_attr "$file"; then
    echo "panic-overlay guard: FAIL ($file: panic-overlay is missing the \`hidden\` attribute)"
    echo "  The crash hook removes \`hidden\` to reveal the card. Without the attribute"
    echo "  the card is visible on every load, which is the bug this guard exists for."
    fail=1
  fi

  style=$(extract_style "$file")
  if [ -z "$style" ]; then
    echo "panic-overlay guard: FAIL ($file: panic-overlay has no inline style attribute)"
    echo "  The card renders with inline styles so the overlay paints correctly"
    echo "  even if styles.css is late or missing. Without them the fallback is gone."
    return 2
  fi

  # Pull the last `display:<value>` declaration (CSS last-wins within one
  # attribute). Strip surrounding whitespace.
  display=$(printf '%s' "$style" |
    tr ';' '\n' |
    awk -F: 'tolower($1) ~ /^[[:space:]]*display[[:space:]]*$/ { v = $2 } END { print v }' |
    sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//')

  if [ -z "$display" ]; then
    echo "panic-overlay guard: FAIL ($file: panic-overlay inline style has no display declaration)"
    echo "  The card needs \`display:none\` in its inline style so a missing"
    echo "  stylesheet cannot leave it painting over the start page."
    fail=1
  elif [ "$display" != "none" ]; then
    echo "panic-overlay guard: FAIL ($file: panic-overlay inline style sets display:$display, not display:none)"
    echo "  An inline \`display:\` other than \`none\` paints over the start page on"
    echo "  every load and beats \`[hidden]\` on specificity. The crash hook"
    echo "  flips the display to \`flex\` when it reveals the card."
    fail=1
  fi

  if [ "$fail" -eq 0 ]; then
    echo "panic-overlay guard: OK ($file panic-overlay hidden by default)"
  fi
  return "$fail"
}

case "${1:-}" in
  --check)
    if [ $# -ne 2 ]; then
      echo "panic-overlay guard: FAIL (--check needs FILE)"
      exit 2
    fi
    check "$2"
    exit $?
    ;;
  --self-test)
    tmp=$(mktemp -d) || exit 2
    trap 'rm -r "$tmp"' EXIT
    status=0

    # The shape the ticket describes: hidden plus display:flex, so the
    # card shows anyway.
    cat > "$tmp/visible.html" <<'EOF'
<!doctype html><html><body>
<div id="panic-overlay"
     hidden
     role="alertdialog"
     style="position:fixed;inset:0;display:flex;align-items:center;">
</div>
</body></html>
EOF

    # No display declaration at all (the browser default for a div is
    # block, so the card still paints).
    cat > "$tmp/no-display.html" <<'EOF'
<!doctype html><html><body>
<div id="panic-overlay"
     hidden
     role="alertdialog"
     style="position:fixed;inset:0;align-items:center;">
</div>
</body></html>
EOF

    # Hidden attribute missing: even with display:none the card would
    # reappear the moment any later rule flipped display.
    cat > "$tmp/no-hidden.html" <<'EOF'
<!doctype html><html><body>
<div id="panic-overlay"
     role="alertdialog"
     style="position:fixed;inset:0;display:none;">
</div>
</body></html>
EOF

    # The fixed shape: hidden plus display:none.
    cat > "$tmp/ok.html" <<'EOF'
<!doctype html><html><body>
<div id="panic-overlay"
     hidden
     role="alertdialog"
     style="position:fixed;inset:0;display:none;align-items:center;">
</div>
</body></html>
EOF

    out=$(bash "$0" --check "$INDEX_FILE" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (the real $INDEX_FILE was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: the repository's own $INDEX_FILE passes"
    fi

    out=$(bash "$0" --check "$tmp/visible.html" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (display:flex did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    elif ! printf '%s' "$out" | grep -q 'display:flex'; then
      echo "self-test: FAIL (the failure did not name the display value)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: display:flex in the inline style fails the guard"
    fi

    out=$(bash "$0" --check "$tmp/no-display.html" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (no display declaration did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: an inline style with no display declaration fails the guard"
    fi

    out=$(bash "$0" --check "$tmp/no-hidden.html" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 1 ]; then
      echo "self-test: FAIL (missing hidden attribute did not fail the guard, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: a panic-overlay without the hidden attribute fails the guard"
    fi

    out=$(bash "$0" --check "$tmp/ok.html" 2>&1) && rc=0 || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "self-test: FAIL (the corrected shape was rejected, exit $rc)"
      printf '%s\n' "$out"
      status=1
    else
      echo "self-test: hidden plus display:none passes the guard"
    fi

    [ "$status" -eq 0 ] && echo "panic-overlay guard self-test: clean"
    exit "$status"
    ;;
  "")
    ;;
  *)
    echo "panic-overlay guard: FAIL (unknown argument: $1)"
    exit 2
    ;;
esac

check "$INDEX_FILE"
exit $?
