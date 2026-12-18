#!/usr/bin/env bash
# Guards: Cancel destinations, and the global pointer-cursor rule.
#
# 1. A create/edit form shared by both modes must send Cancel back to the
#    record being edited (a mode-derived `cancel_route`), never to a fixed
#    list route. Create-only pages legitimately cancel to their list, so the
#    compliant set is pinned below: a new Cancel-in-Link site, or a shared
#    form regressing to a literal route, fails this guard.
#
#    There is a second shape. A Cancel that can discard unsaved work
#    confirms first, so it is a Button whose handler routes, not a Link with a
#    `to:`. The destination rule is unchanged and still pinned; only the way it
#    is expressed differs, so those files move to the second list below.
# 2. Tailwind v4's preflight sets `button { cursor: default }`. The base-layer
#    rule in input.css is the app's only compensation; fail if it is dropped.
#
# SPEC-2.1.1: no-arg invocation, exit 0 / nonzero FAIL contract.
# SPEC-2.1.3: intentionally no --self-test mode - the pinned-list diff and the
# live knowledge_base.rs/input.css checks below run against real source on
# every invocation, which is this guard's own test.
set -u
cd "$(dirname "$0")/.." || exit 2

status=0

# Every `Link { to: <route>, ... "Cancel" }` site, as "file:<route expression>".
# `cancel_route` = mode-aware (shared create/edit form). A literal Route::*List
# = create-only page with no edit route (verified against the Route enum in
# src/lib.rs).
expected=$(
  cat <<'EOF'
src/pages/assets.rs:Route::AssetList {}
src/pages/billing.rs:Route::InvoiceList {}
src/pages/company_role_edit.rs:back_route.clone()
src/pages/contacts.rs:cancel_route.clone()
src/pages/contacts.rs:cancel_route.clone()
src/pages/contracts.rs:cancel_route.clone()
src/pages/projects.rs:Route::ProjectList {}
src/pages/quotes.rs:cancel_route.clone()
src/pages/settings_contact_roles.rs:Route::ContactRolesList {}
src/pages/tickets.rs:Route::TicketList {}
src/pages/time.rs:Route::TimeEntryList {}
EOF
)

# Match the `to:` line of a Link or LinkButton whose body reaches "Cancel"
# within a few lines, which is the shape every cancel-navigation site uses.
# `LinkButton` is not reformatted by rustfmt (it lives inside an rsx! macro),
# so its `to:` and "Cancel" can land on the very same line; extract() stops
# at the first depth-0 comma so trailing props (variant, class, ...) on that
# line do not get swept into the route expression.
actual=$(
  for f in src/pages/*.rs; do
    awk -v file="$f" '
      function extract(s,    depth, i, c, out) {
        depth = 0
        for (i = 1; i <= length(s); i++) {
          c = substr(s, i, 1)
          if (c == "{" || c == "(") depth++
          else if (c == "}" || c == ")") depth--
          else if (c == "," && depth == 0) return substr(s, 1, i - 1)
        }
        return s
      }
      /to: / {
        rest = $0
        sub(/^.*to: /, "", rest)
        route = extract(rest)
        if ($0 ~ /"Cancel"/) { print file ":" route; pending = ""; next }
        pending = route; count = 0; next
      }
      pending != "" {
        if ($0 ~ /"Cancel"/) { print file ":" pending; pending = ""; next }
        if (++count > 4) pending = ""
      }
    ' "$f"
  done | sort
)

# SPEC-2.5.5 (1/3): fail if the sorted set of Link-rendered Cancel
# destinations differs at all from the pinned expected set, diffing them.
if [ "$actual" != "$(printf '%s\n' "$expected" | sort)" ]; then
  echo "cancel-route guard: FAIL (Cancel destinations changed)"
  echo "--- expected (pinned) / +++ found:"
  diff <(printf '%s\n' "$expected" | sort) <(printf '%s\n' "$actual") || true
  echo "A shared create/edit form must cancel to the record (cancel_route);"
  echo "update scripts/check-cancel-routes.sh when adding a create-only form."
  status=1
fi

# Cancel controls that confirm before discarding. These are a
# Button, not a Link, because they have to ask first, so the `to:` scan above
# cannot see them. Same rule: the destination is the mode-derived
# `cancel_route`, and an untouched form still leaves without a prompt.
#
# The last pattern was loosened from `if dirty() {` to `if dirty()`: an
# image upload on a new article creates the article, so the gate is now
# `dirty() || auto_created()`. What is being guarded is that SOMETHING gates the
# prompt, not the exact expression - a form with nothing to lose still leaves at
# once, and the page's own test pins the full condition.
# SPEC-2.5.5 (2/3): separately and unconditionally check
# knowledge_base.rs's non-Link confirm-before-cancel control.
for f in src/pages/knowledge_base.rs; do
  # Only the shipping code. These files carry tests that quote the very
  # patterns below to assert on them, so a whole-file grep would match the
  # assertions rather than the page and pass with the feature ripped out.
  code=$(sed '/^#\[cfg(test)\]/,$d' "$f")
  if ! printf '%s' "$code" | grep -q '"Cancel"'; then
    echo "cancel-route guard: FAIL ($f lost its Cancel control)"
    status=1
  elif ! printf '%s' "$code" | grep -q 'let to = cancel_route.clone();' ||
    ! printf '%s' "$code" | grep -q 'navigator.push(to.clone());'; then
    echo "cancel-route guard: FAIL ($f: a confirmed Cancel must still route to"
    echo "cancel_route, the record being edited, not to a fixed list route)"
    status=1
  elif ! printf '%s' "$code" | grep -q 'confirming_cancel.set(true)' ||
    ! printf '%s' "$code" | grep -q 'if dirty()'; then
    echo "cancel-route guard: FAIL ($f: a confirmed Cancel must ask only when"
    echo "there is something to lose; an untouched form leaves immediately)"
    status=1
  fi
done

# SPEC-2.5.5 (3/3): separately and unconditionally check input.css's
# base-layer cursor: pointer rule on enabled buttons.
if ! grep -qE '^\s*button:not\(:disabled\),' input.css ||
  ! grep -qE '^\s*cursor: pointer;' input.css; then
  echo "cursor-pointer guard: FAIL (input.css lost the base-layer pointer rule)"
  echo "Tailwind v4 preflight sets button { cursor: default }; the rule restores it."
  status=1
fi

[ "$status" -eq 0 ] && echo "cancel-route + cursor-pointer guards: clean"
exit "$status"
