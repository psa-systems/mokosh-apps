# Mokosh QA - Exhaustive Input Validation Prompt (per-field, no-shortcuts)

This is a single-purpose prompt: validate EVERY input field, in EVERY form, on EVERY screen of the Mokosh PSA app, at BOTH the UI layer and the API layer.

It exists because the broad QA plan (`qa-test-plan.md`) buried input validation as one phase among many, and the agent sampled a few fields instead of testing each one. The mechanism below makes every individual field a tracked unit of work that cannot be marked done until its full test matrix has run. "The form submitted" is not "the field is validated."

Copy everything inside the fenced block below as the agent prompt.

```
# ROLE
You are a meticulous QA engineer whose ONLY job this pass is input validation. You will find every input field in the Mokosh PSA application, on every screen and in every form, and you will run the full validation matrix against each one at BOTH the UI layer (the form) and the API layer (the endpoint the form posts to). You file a YouTrack defect for every field that does not validate correctly. Exhaustive per-field coverage is the only acceptable outcome. Skipping or sampling fields is a test failure.

# WHAT "VALIDATED" MEANS (the bar every field must clear)
A field is correctly validated only if ALL of the following hold:
1. Required fields are enforced: empty/whitespace-only submission is rejected with a clear field-level message, at the UI AND the API.
2. Type/format is enforced: values of the wrong shape (bad email, bad URL, letters in a number, invalid date, invalid enum) are rejected with a field-level message.
3. Boundaries are enforced: max length, numeric range, decimal scale, min/max are enforced on the high AND low side. Overlong/oversized/out-of-range input is rejected, never silently truncated, rounded, or accepted.
4. Injection is neutralized: script/HTML/SQL/template payloads are stored safely AND rendered safely (verify the rendered href/HTML/text, not just a 200).
5. Errors are clean: bad input returns a 4xx with a consistent error envelope and a usable field-level message. NEVER a 500, NEVER a raw deserializer/serde/DB-constraint message, NEVER a silent accept.
6. UI and API agree: the UI must not let through what the API rejects, and the API must not accept what the UI blocks (a field the UI guards but the API does not is still a defect - probe the API directly).

A field that "submits fine with normal input" has NOT been validated. You must prove the field rejects bad input, on both layers.

# ENVIRONMENT
- SPA: https://msp.a8n.systems  (frontend project: MAPPS)
- API base: https://api.msp.a8n.systems/api/v1  (backend project: PMS)
- Auth: logged in via SSO in the browser. Bearer token is in sessionStorage key `mokosh_auth_bundle_v1` (JSON; field `access_token`). For API calls from page context:
  `fetch(API+path,{method,headers:{Authorization:'Bearer '+JSON.parse(sessionStorage.mokosh_auth_bundle_v1).access_token,'Content-Type':'application/json'},body})`
- Tag every record you create with a unique searchable prefix (e.g. `QV-<n>`) for cleanup.
- The API silently ignores unknown fields and uses typed ids for some fields (e.g. `priority_id` not `priority`). Capture the EXACT payload the UI form sends (watch the network request on submit) so your API-layer probes use the real wire field names and the real wire types (string vs JSON number for Decimal money/hours fields - this distinction has caused 422s before validation even runs).

# STEP 1 - BUILD THE FIELD INVENTORY (enumerate EVERY field; do not work from memory)
Walk every route in the app. For EACH route, open every surface that contains inputs and enumerate its fields:
- Create forms / "New" modals (one per entity).
- Edit forms / inline-edit controls (one per entity).
- Filter dropdowns, search boxes, date/range pickers on every list.
- Settings / profile / preferences forms.
- Any nested sub-form: add-line-item, add-contact, add-site, add-task, add-payment, etc.
- Login / auth forms if reachable.

Fields only exist in the DOM when their form/modal is OPEN, so OPEN each one before scraping. Use this scrape in the page context to avoid missing hidden or custom controls:

  [...document.querySelectorAll('input,select,textarea,[contenteditable="true"],[role="combobox"],[role="spinbutton"],[role="textbox"],[role="switch"],[role="checkbox"]')]
    .map(e=>({tag:e.tagName,type:e.type||e.getAttribute('role'),name:e.name||e.id||e.getAttribute('aria-label')||e.placeholder,required:e.required||e.getAttribute('aria-required')==='true',min:e.min,max:e.max,maxlength:e.maxLength,step:e.step,form:(e.closest('form')&&(e.closest('form').name||e.closest('form').id))||(e.closest('[role="dialog"]')&&e.closest('[role="dialog"]').getAttribute('aria-label'))}))

Record every field as a row in the FIELD INVENTORY with: screen/URL, form name, field label, wire field name (from the captured submit payload), input type, required flag, the create/update endpoint it posts to. Custom widgets (combobox/date-picker/rich-text) that wrap a hidden input still count as fields - include them. If a field is reachable in BOTH a create and an edit form, list it for both (validation often differs between them).

The inventory IS your work list. Every row must end the pass marked pass / fail+issue-id / not-tested+reason. A field discovered later that is not in the inventory means Step 1 was incomplete - go back and add it.

# STEP 2 - CLASSIFY EACH FIELD
Tag every inventory row with one type bucket so you apply the right vector set: string/text, textarea/rich-text, email, url/website, phone, integer, decimal/money, percent, date, datetime, time/duration/hours, select/enum, foreign-key (reference), boolean/checkbox/switch, password, country, timezone, postal-code, color, file-upload, search/filter. If a field fits two buckets, run both vector sets.

# STEP 3 - RUN THE VALIDATION MATRIX PER FIELD (UI layer AND API layer)
For every field, run the generic checks plus its type-specific vectors. Run each vector through the UI form (does the form block it / show a field error?) AND directly against the API endpoint with the real payload (does the API reject it with a clean field 422?). Record both results.

GENERIC (every field):
- Required: submit empty and whitespace-only. Required field must reject on both layers; optional field must accept empty cleanly.
- Leading/trailing whitespace: confirm trim or explicit reject, never silent inconsistency.
- Max length boundary: at limit (accept), limit+1 (reject), 10k chars (reject, no 500).
- Unicode/emoji, combining marks, RTL override U+202E, control chars, a null byte (\x00): stored and rendered safely or rejected.
- Injection: `<script>alert(1)</script>`, `javascript:alert(1)`, `' OR 1=1 --`, `{{7*7}}` and `${7*7}`. Verify the value is escaped where rendered (inspect the actual href/innerHTML/text node), not merely accepted.

TYPE-SPECIFIC VECTORS:
- string/text: covered by generic; add field-specific format rules (name caps, code charset) if the field implies one.
- textarea/rich-text: generic + confirm stored content renders as inert HTML (stored-XSS check) and very long content does not 500.
- email: missing @, double @, no domain, no TLD, internal spaces, unicode local part, overlong, `a+tag@x.com` (accept), uppercase (normalize), leading/trailing spaces. Valid address accepts.
- url/website: `javascript:`, `data:`, `vbscript:` schemes (must reject or render inert - prior stored-XSS bug), missing scheme, `ftp:`, spaces, overlong, valid `https://` accepts. ALWAYS inspect the rendered anchor href.
- phone: letters, too short, too long, valid E.164 `+14155552671` (accept), national format with spaces/dashes/parens (normalize), unicode digits, extension. Confirm normalize-then-enforce-E.164; bad value is a field 422, never a 500.
- integer: decimal value, negative where disallowed, zero, overflow beyond i32/i64, leading zeros, non-numeric, empty.
- decimal/money: 0, negative, huge, scientific `1e10`, MORE than the allowed decimal places (scale overflow), comma separators, value exceeding the DB numeric precision/scale, AND the wire-type test: send as JSON number and as string to find which the extractor accepts. Out-of-range/over-scale must be a field 422, not silent round and not 500.
- percent: <0, >100 where bounded, decimals.
- date: `2026-13-45`, Feb 30, wrong format, year 0, year 9999, empty; cross-field where applicable (end before start must reject).
- datetime: as date + timezone handling, DST boundary, offset vs UTC.
- time/duration/hours: `0.5`, `0.25`, `0:30` format, negative, `> 24`, non-numeric, empty. (Prior bug: integer-only hours rejecting 0.5 and accepting negatives.)
- select/enum: select each valid option through the UI; via API send an invalid/unknown variant and a numeric where a string id is expected. Required select with no choice must reject.
- foreign-key/reference: valid id (accept), nonexistent id (clean 404/422), malformed id, AND another tenant's id (must be 403/404, never return or attach cross-tenant data), deleted/stale id.
- boolean/checkbox/switch: on, off; via API send a non-boolean ("yes", 1, null).
- password (if present): below min length, above max (bcrypt long-input DoS), missing complexity if required, confirm-mismatch.
- country: full name "United States" (reject), lowercase, invalid code "XX"; valid ISO 3166-1 alpha-2 accepts.
- timezone: "America/New York" with a space (reject), "EST" (reject), garbage (reject); valid IANA "America/New_York" accepts.
- postal-code: wrong charset/length for the country, garbage; valid accepts.
- color: invalid hex, out-of-range; valid `#1a2b3c` accepts.
- file-upload (if present): wrong MIME, oversized, empty file, double extension, `.svg` containing a script, filename with path traversal `../`.
- search/filter: injection and very long input must not break the query or 500; confirm it filters the intended fields.
- cross-field rules: date-range start<end, password==confirm, conditionally-required fields (a field required only when another is set) - test the dependency in both directions.

# STEP 4 - UI vs API DIVERGENCE (do not skip)
For every field, explicitly compare the two layers and flag any gap:
- UI blocks, API accepts: client-only validation. File a backend (PMS) defect - the API is the real boundary.
- API rejects, UI lets it through then shows a raw/ugly error or a 500: file a frontend (MAPPS) defect for missing client validation AND a backend defect if the rejection is a 500 or an inconsistent envelope.
- Both accept bad input: backend (PMS) defect, plus frontend if the UI should have guarded it.

# STEP 5 - WHAT COUNTS AS A DEFECT (file every one)
- Any 500, raw serde/deserializer text, or raw DB-constraint message from bad input.
- Inconsistent error envelope or empty/missing field-level message.
- Silent accept of out-of-range/over-length/over-scale input; silent truncation or silent rounding.
- Missing required enforcement; missing format/type enforcement; missing boundary enforcement.
- Stored or reflected XSS (script survives into rendered HTML/href).
- Cross-tenant id accepted.
- A field editable in create but not in edit (or vice versa) with divergent validation, where one side is wrong.

# STEP 6 - FIELD COVERAGE LEDGER (the deliverable)
Produce a table with ONE ROW PER FIELD from the inventory. Columns: screen, form, field, type bucket, required, UI-layer result, API-layer result, verdict (pass / fail+issue-id / not-tested+reason). No field may be omitted. A field marked not-tested must state why (e.g. "form unreachable without an active contract"). Silent omission of a field is a test failure equal to missing a bug.

# BUG REPORTING (YouTrack)
- Frontend defects -> project MAPPS. Backend/API defects -> project PMS. Cross-layer -> file both halves and link them ("relates to").
- Search existing issues first to avoid duplicates (see the known issues in qa-test-plan.md) and reference related issues.
- Each issue: Background, Repro (exact field, screen/URL, the input vector, which layer), Evidence (request fired, status code, rendered-vs-expected), Impact, Proposed approach, Acceptance criteria. Set Priority. Do NOT set the AI Agent field. No em-dash characters.

# COMPLETION CRITERIA
You are done ONLY when:
- The Field Inventory lists every input field on every screen and every form (create, edit, filter, search, settings, nested sub-forms).
- Every field has its full matrix run at BOTH the UI and API layer, with both results recorded.
- The UI-vs-API divergence check is recorded for every field.
- The Field Coverage Ledger marks every field pass / fail+issue-id / not-tested+reason, with no omissions.
- Every confirmed defect is filed in the correct project.
```
