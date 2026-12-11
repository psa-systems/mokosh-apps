#!/usr/bin/env nu

# SPEC-1.12.10: shape guard for the develop branch model across the
# mokosh-apps workflows that SPEC-1.12 constrains:
#   - .forgejo/workflows/check.yml
#   - .forgejo/workflows/build-oci-image.yml
#   - .forgejo/workflows/publish-docs.yml
#   - .forgejo/workflows/types-pin-drift.yml
#
# Fails the recipe when a trigger set, a job split, the concurrency rule,
# or the image-publisher mode table drifts from SPEC-1.12.
#
# Run as:
#   scripts/check-develop-model.nu
#   scripts/check-develop-model.nu --self-test
#
# Exit codes:
#   0 real gate passes, or self-test's negative fixture failed as expected
#   1 one or more checks fail
#   2 configuration fault

def workflow-path [name: string]: nothing -> string {
    [".forgejo" "workflows" $name] | path join
}

def line-starts-with-head [body: string, head: string]: nothing -> bool {
    let target = ("  " + $head + ":")
    $body | lines | any {|l| ($l | str trim --right) == $target }
}

def line-is-branch-entry [body: string, branch: string]: nothing -> bool {
    $body | lines | any {|l|
        let t = ($l | str trim)
        $t == ("- " + $branch) or $t == ('- "' + $branch + '"')
    }
}

# The indented lines under a two-space key (`  push:`), or an empty list when absent.
def block-under [body: string, head: string]: nothing -> list<string> {
    let ls = ($body | lines)
    let found = ($ls | enumerate | where {|e| ($e.item | str trim --right) == ("  " + $head + ":") } | get index)
    if ($found | is-empty) {
        return []
    }
    $ls | skip (($found | first) + 1) | take while {|l| ($l | str starts-with "    ") or ($l | str trim | is-empty) }
}

def block-has-entry [block: list<string>, entry: string]: nothing -> bool {
    $block | any {|l|
        let t = ($l | str trim)
        $t == ("- " + $entry) or $t == ('- "' + $entry + '"')
    }
}

# The job ids under `jobs:` mapped to their lines.
def job-blocks [body: string]: nothing -> record {
    let ls = ($body | lines)
    let starts = ($ls | enumerate | where {|e| $e.item =~ '^  [A-Za-z0-9_-]+:\s*$' } | get index)
    mut jobs = {}
    for s in $starts {
        let id = ($ls | get $s | str trim | str replace --regex ':$' "")
        let lines = ($ls | skip ($s + 1) | take while {|l| not ($l =~ '^  [A-Za-z0-9_-]+:\s*$') and not ($l =~ '^[A-Za-z]') })
        $jobs = ($jobs | insert $id $lines)
    }
    $jobs
}

def run-check-yml [body: string]: nothing -> list<string> {
    mut failures = []

    # SPEC-1.12.3: push lists exactly main and carries no paths-ignore; SPEC-1.12.4: pull_request lists develop and main.
    let push = (block-under $body "push")
    let pull = (block-under $body "pull_request")
    if ($push | is-empty) {
        $failures = ($failures | append "check.yml: `on.push` is missing \(SPEC-1.12.3\)")
    }
    if not (block-has-entry $push "main") {
        $failures = ($failures | append "check.yml: push.branches must include main \(SPEC-1.12.3\)")
    }
    if (block-has-entry $push "develop") {
        $failures = ($failures | append "check.yml: push.branches must NOT include develop \(SPEC-1.12.3\)")
    }
    if ($body | lines | any {|l| ($l | str trim) =~ '^paths-ignore:' }) {
        $failures = ($failures | append "check.yml: a trigger carries paths-ignore \(SPEC-1.12.3, SPEC-1.12.4\)")
    }
    for branch in [develop main] {
        if not (block-has-entry $pull $branch) {
            $failures = ($failures | append $"check.yml: pull_request.branches must include ($branch) \(SPEC-1.12.4\)")
        }
    }

    let jobs = (job-blocks $body)
    for job in [format check-full dependency-scan check-specification] {
        if ($job not-in ($jobs | columns)) {
            $failures = ($failures | append $"check.yml: job `($job):` is missing \(SPEC-1.12.1, SPEC-1.12.2, SPEC-1.12.6\)")
        }
    }

    # SPEC-1.12.1: only check-full compiles, so a pull request into develop compiles nothing.
    let compile = '^\s*(run:\s*)?(cargo (clippy|check|build|test)|just (check-clippy|check-web|check-desktop|test))\b'
    for id in ($jobs | columns) {
        let compiles = ($jobs | get $id | any {|l| $l =~ $compile })
        if $compiles and $id != "check-full" {
            $failures = ($failures | append $"check.yml: job `($id)` compiles but is not `check-full` \(SPEC-1.12.1\)")
        }
    }

    # SPEC-1.12.2: check-full gates on a PR whose base is main, so the
    # develop-to-main promotion PR blocks merge on the full suite.
    let check_full_guard = "github.event_name == 'pull_request' && github.base_ref == 'main'"
    if not ($body | str contains $check_full_guard) {
        $failures = ($failures | append $"check.yml: `check-full` must carry `if: ${{ ($check_full_guard) }}` \(SPEC-1.12.2\)")
    }
    # SPEC-1.12.6: dependency-scan runs on every pull request, so a known
    # vulnerability blocks the merge regardless of target branch.
    let dep_scan = ($jobs | get -o dependency-scan | default [])
    if not ($dep_scan | any {|l| ($l | str trim) =~ '^if:.*github\.event_name == .pull_request.' }) {
        $failures = ($failures | append "check.yml: `dependency-scan` must run `if` the event is a pull_request \(SPEC-1.12.6\)")
    }
    if not ($body | str contains "cancel-in-progress: ${{ github.event_name == 'pull_request' }}") {
        $failures = ($failures | append "check.yml: concurrency must cancel-in-progress only on pull_request \(SPEC-1.12.5\)")
    }
    $failures
}

def run-image-build-yml [body: string]: nothing -> list<string> {
    mut failures = []

    # SPEC-1.12.7: push.branches must include main and
    # must NOT include develop. The OCI image is cut from main; develop gates
    # code only.
    if not (line-is-branch-entry $body "main") {
        $failures = ($failures | append "build-oci-image.yml: push.branches must include main \(SPEC-1.12.7\)")
    }
    if (line-is-branch-entry $body "develop") {
        $failures = ($failures | append "build-oci-image.yml: push.branches must NOT include develop \(SPEC-1.12.7\)")
    }
    for marker in [
        '$ref_name == "main"'
        '"latest"'
    ] {
        if not ($body | str contains $marker) {
            $failures = ($failures | append $"build-oci-image.yml: mode resolver must carry marker `($marker)` \(SPEC-1.12.7\)")
        }
    }
    # The retired develop-dry-run disjunct in the dry_run derivation must be gone.
    if ($body | str contains '$ref_name == "develop"') {
        $failures = ($failures | append "build-oci-image.yml: mode resolver still references `$ref_name == \"develop\"`; the inverted develop-model trims this")
    }
    $failures
}

# SPEC-1.12.8: staging publishes from main, production from v* tags, never develop.
def run-publish-docs-yml [body: string]: nothing -> list<string> {
    mut failures = []
    if not (line-starts-with-head $body "push") {
        $failures = ($failures | append "publish-docs.yml: `on.push` is missing \(SPEC-1.12.8\)")
    }
    if not (line-is-branch-entry $body "main") {
        $failures = ($failures | append "publish-docs.yml: push.branches must include main \(SPEC-1.12.8\)")
    }
    if not (line-is-branch-entry $body "v*") {
        $failures = ($failures | append "publish-docs.yml: push.tags must include v* \(SPEC-1.12.8\)")
    }
    if (line-is-branch-entry $body "develop") {
        $failures = ($failures | append "publish-docs.yml: push.branches must NOT include develop \(SPEC-1.12.8\)")
    }
    $failures
}

# types-pin-drift.yml may or may not have a push trigger. If it does, develop
# must be in it alongside main. If it is cron-only or dispatch-only, nothing
# to assert.
def run-types-pin-drift-yml [body: string]: nothing -> list<string> {
    mut failures = []
    let has_push_block = (line-starts-with-head $body "push")
    if $has_push_block {
        for branch in [develop main] {
            if not (line-is-branch-entry $body $branch) {
                $failures = ($failures | append $"types-pin-drift.yml: push trigger present but missing `($branch)` \(SPEC-1.12.9\)")
            }
        }
    }
    $failures
}

def run []: nothing -> int {
    let targets = [
        { name: "check.yml",            path: (workflow-path "check.yml"),            kind: "check" }
        { name: "build-oci-image.yml",  path: (workflow-path "build-oci-image.yml"),  kind: "image" }
        { name: "publish-docs.yml",     path: (workflow-path "publish-docs.yml"),     kind: "publish-docs" }
        { name: "types-pin-drift.yml",  path: (workflow-path "types-pin-drift.yml"),  kind: "types-pin-drift" }
    ]

    mut failures = []

    for t in $targets {
        if not ($t.path | path exists) {
            print --stderr $"FAIL: ($t.path): expected workflow file is missing"
            return 2
        }
        let body = (open --raw $t.path | decode utf8)
        let new = if $t.kind == "check" {
            run-check-yml $body
        } else if $t.kind == "image" {
            run-image-build-yml $body
        } else if $t.kind == "publish-docs" {
            run-publish-docs-yml $body
        } else {
            run-types-pin-drift-yml $body
        }
        $failures = ($failures | append $new)
    }

    if ($failures | is-not-empty) {
        for f in $failures {
            print --stderr $"FAIL: ($f)"
        }
        print --stderr $"check-develop-model: ($failures | length) failure\(s)"
        return 1
    }

    print $"check-develop-model: develop branch model shape is intact across ($targets | length) workflows"
    return 0
}

def self-test-check-yml []: nothing -> bool {
    let good = ([
        "on:"
        "  push:"
        "    branches:"
        "      - main"
        "  pull_request:"
        "    branches:"
        "      - develop"
        "      - main"
        "concurrency:"
        "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}"
        "jobs:"
        "  format:"
        "    run: cargo fmt --all --check"
        "  check-specification:"
        "    name: Specification scope"
        "  check-full:"
        "    if: ${{ github.event_name == 'pull_request' && github.base_ref == 'main' }}"
        "    run: cargo clippy --locked"
        "  dependency-scan:"
        "    if: ${{ github.event_name == 'pull_request' && github.head_ref != 'specification' }}"
        ""
    ] | str join "\n")
    let broken = [
        ($good | str replace "      - main\n  pull_request" "      - main\n      - develop\n  pull_request")
        ($good | str replace "  push:\n" "  push:\n    paths-ignore:\n      - LICENSE\n")
        ($good | str replace "  check-specification:" "  extra:\n    run: cargo clippy\n  check-specification:")
        ($good | str replace "  format:\n" "  format:\n    run: cargo test --lib\n")
        ($good | str replace "      - develop\n" "")
        ($good | str replace "  check-specification:\n    name: Specification scope\n" "")
    ]
    (run-check-yml $good | is-empty) and ($broken | all {|b| run-check-yml $b | is-not-empty })
}

def self-test-publish-docs []: nothing -> bool {
    let good = "on:\n  push:\n    branches:\n      - main\n    tags:\n      - \"v*\"\n"
    let broken = [
        ($good | str replace "- main" "- develop")
        ($good | str replace "      - main\n" "      - main\n      - develop\n")
        ($good | str replace "      - \"v*\"\n" "")
    ]
    (run-publish-docs-yml $good | is-empty) and ($broken | all {|b| run-publish-docs-yml $b | is-not-empty })
}

def self-test []: nothing -> int {
    if not (self-test-check-yml) {
        print --stderr "FAIL: self-test: the check.yml checks accept a broken fixture or reject a good one"
        return 2
    }
    if not (self-test-publish-docs) {
        print --stderr "FAIL: self-test: the publish-docs.yml checks accept a broken fixture or reject a good one"
        return 2
    }
    let tmp = (mktemp --tmpdir --directory)
    let dir = ([$tmp ".forgejo" "workflows"] | path join)
    mkdir $dir

    "on:\n  pull_request:\n    branches: [main]\njobs:\n  cargo:\n    runs-on: whatever\n" | save --force ([$dir "check.yml"] | path join)
    for name in [build-oci-image.yml publish-docs.yml types-pin-drift.yml] {
        "---\n" | save --force ([$dir $name] | path join)
    }

    cd $tmp
    let result = (^nu ([$env.FILE_PWD "check-develop-model.nu"] | path join) | complete)
    cd -

    rm --recursive $tmp

    if $result.exit_code == 1 {
        print "check-develop-model: self-test passed (negative fixture fails as expected)"
        return 0
    }
    print --stderr $"FAIL: self-test produced exit code ($result.exit_code); the guard must fail a broken fixture"
    return 2
}

def main [--self-test] {
    let code = if $self_test { self-test } else { run }
    exit $code
}
