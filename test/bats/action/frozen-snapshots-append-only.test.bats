# The append-only gate's SKIP predicate. It shipped globbing
# `src/generated/*/*.pointers.sol` — a filename no deploy repo has ever written,
# since frozen records are `src/generated/<tag>/<Name>.sol` — so the gate skipped
# in exactly the repos it exists for and was a no-op org-wide
# (rainlanguage/rainix#341). These cover which trees reach the check and which do
# not, against the record shape deploy repos actually carry.
#
# Where the record lives is one value, `rainix-static generated-dir` (rainlanguage/rainix#313).

setup() {
  repo_root="$(cd "$BATS_TEST_DIRNAME/../../.." && pwd)"
  action="$repo_root/.github/actions/frozen-snapshots-append-only/action.yml"
  action_script="$(yq -r '.runs.steps[0].run' "$action")"
  generated_dir_action="$repo_root/.github/actions/generated-dir/action.yml"
  workflow="$repo_root/.github/workflows/rainix-copy-artifacts.yaml"
  rainix_static_ref="path:$repo_root#rainix-static"
  generated="$(rainix-static generated-dir)"
  # Neither the canonical value nor a prefix of it.
  other_dir="gen/out"
  work="$(mktemp -d)"
  github_output="$(mktemp)"
}

teardown() {
  rm -rf "$work" "$github_output"
}

# Stubs echo argv so nothing fetches or builds; only `nix run … generated-dir` answers, as $STUB_GENERATED_DIR or the real binary.
run_stubbed() {
  [ -n "$1" ] || return 1
  cd "$work" || return 1
  ACTION_SCRIPT="$1" \
    GITHUB_ACTION_PATH="$2" \
    GITHUB_BASE_REF="${base_ref:-}" \
    GITHUB_OUTPUT="$github_output" \
    GENERATED_DIR="${GENERATED_DIR:-}" \
    STUB_GENERATED_DIR="${STUB_GENERATED_DIR:-}" \
    STUB_LOOKUP_FAILS="${STUB_LOOKUP_FAILS:-}" \
    bash -c '
      git() {
        # Report a non-shallow checkout so the unshallow branch stays out of the
        # way; everything else just records that it was called.
        if [ "$1 $2" = "rev-parse --git-dir" ]; then
          printf "%s\n" "$PWD/.git"
          return 0
        fi
        printf "git"
        printf " <%s>" "$@"
        printf "\n"
      }
      nix() {
        if [ "${!#}" = "generated-dir" ]; then
          { printf "nix"; printf " <%s>" "$@"; printf "\n"; } >&2
          [ -z "$STUB_LOOKUP_FAILS" ] || return 1
          if [ -n "$STUB_GENERATED_DIR" ]; then
            printf "%s\n" "$STUB_GENERATED_DIR"
          else
            rainix-static generated-dir
          fi
          return
        fi
        printf "nix"
        printf " <%s>" "$@"
        printf "\n"
      }
      export -f git nix
      bash -c "$ACTION_SCRIPT"
    '
}

run_gate() {
  base_ref="${1:-}" run_stubbed "$action_script" \
    "$repo_root/.github/actions/frozen-snapshots-append-only"
}

run_generated_dir_action() {
  run_stubbed "$(yq -r '.runs.steps[0].run' "$generated_dir_action")" \
    "$repo_root/.github/actions/generated-dir"
}

copy_artifacts_guard() {
  local body
  body="$(yq -r '.jobs.copy-artifacts.steps[] | select(.name == "Regenerate generated sources") | .run' "$workflow")"
  GENERATED_DIR="$1" run_stubbed "$body" ""
}

@test "a deploy repo's real record shape reaches the check instead of skipping" {
  # THE regression: this is the tree rain.factory.deploy carries, and the
  # `*.pointers.sol` glob skipped it.
  mkdir -p "$work/$generated/0_1_9" "$work/$generated/candidate"
  touch "$work/$generated/0_1_9/CloneFactory.sol"
  touch "$work/$generated/candidate/CloneFactory.sol"

  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" != *"skip"* ]]
  [[ "$output" == *"<snapshots-append-only> <--base> <origin/main>"* ]]
}

@test "a repo with no generated record skips without fetching or checking" {
  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" == *"no generated record; skip"* ]]
  [[ "$output" != *"<--base>"* ]]
  [[ "$output" != *"<fetch>"* ]]
}

@test "a record holding only the rolling candidate still reaches the check" {
  # A deploy repo before its first release. A snapshot deleted from such a
  # branch is still a deletion the check must see.
  mkdir -p "$work/$generated/candidate"
  touch "$work/$generated/candidate/MetaBoard.sol"

  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" != *"skip"* ]]
  [[ "$output" == *"<snapshots-append-only>"* ]]
}

@test "the legacy pointers filename is still checked, not newly skipped" {
  mkdir -p "$work/$generated/0_1_4"
  touch "$work/$generated/0_1_4/CloneFactory.pointers.sol"

  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" == *"<snapshots-append-only>"* ]]
}

@test "the pull_request base ref is the ref the check is pointed at" {
  mkdir -p "$work/$generated/0_1_9"
  touch "$work/$generated/0_1_9/CloneFactory.sol"

  run run_gate release-2026

  [ "$status" -eq 0 ]
  [[ "$output" == *"<--base> <origin/release-2026>"* ]]
  [[ "$output" == *"git <fetch> <--no-tags> <origin> <release-2026>"* ]]
}

@test "a FILE at the generated dir's path is not mistaken for a record" {
  # `-d` and not `-e`: a stray file there is not a record tree, and fetching the
  # base to diff it would fail for nothing.
  mkdir -p "$work/$(dirname "$generated")"
  touch "$work/$generated"

  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" == *"no generated record; skip"* ]]
}

@test "generated-dir prints the one directory generated sources live in" {
  run rainix-static generated-dir

  [ "$status" -eq 0 ]
  [ "$output" = "src/generated" ]
}

@test "the generated-dir action outputs the binary's answer, built from its own checkout" {
  run run_generated_dir_action

  [ "$status" -eq 0 ]
  [[ "$output" == *"nix <run> <$rainix_static_ref> <--> <generated-dir>"* ]]
  [ "$(cat "$github_output")" = "dir=$generated" ]
}

@test "the generated-dir action fails without an output when the lookup fails" {
  STUB_LOOKUP_FAILS=1 run run_generated_dir_action

  [ "$status" -ne 0 ]
  [ ! -s "$github_output" ]
}

@test "the generated-dir action's dir output is the value its lookup step writes" {
  local id
  id="$(yq -r '.runs.steps[0].id' "$generated_dir_action")"
  [ "$id" != "null" ]
  [ "$(yq -r '.outputs.dir.value' "$generated_dir_action")" = "\${{ steps.$id.outputs.dir }}" ]
}

@test "copy-artifacts hands its guard the generated-dir action's output" {
  local lookup guard id
  lookup="$(yq -r '[.jobs.copy-artifacts.steps | to_entries[] | select(.value.uses == "rainlanguage/rainix/.github/actions/generated-dir@main") | .key] | .[0]' "$workflow")"
  guard="$(yq -r '[.jobs.copy-artifacts.steps | to_entries[] | select(.value.name == "Regenerate generated sources") | .key] | .[0]' "$workflow")"
  [ "$lookup" != "null" ]
  [ "$guard" != "null" ]
  [ "$lookup" -lt "$guard" ]
  [ "$(yq -r ".jobs.copy-artifacts.steps[$lookup].if" "$workflow")" = "null" ]
  id="$(yq -r ".jobs.copy-artifacts.steps[$lookup].id" "$workflow")"
  [ "$id" != "null" ]
  [ "$(yq -r ".jobs.copy-artifacts.steps[$guard].env.GENERATED_DIR" "$workflow")" = "\${{ steps.$id.outputs.dir }}" ]
}

@test "copy-artifacts fails sources in the action's dir that have no script/Build.sol" {
  local dir
  run run_generated_dir_action
  [ "$status" -eq 0 ]
  dir="$(sed -n 's/^dir=//p' "$github_output")"
  [ "$dir" = "$generated" ]
  mkdir -p "$work/$dir"

  run copy_artifacts_guard "$dir"

  [ "$status" -eq 1 ]
  [[ "$output" == *"::error::$dir/ is committed but script/Build.sol was not found"* ]]
}

@test "copy-artifacts guards the dir it is handed, whatever it is" {
  mkdir -p "$work/$other_dir"

  run copy_artifacts_guard "$other_dir"

  [ "$status" -eq 1 ]
  [[ "$output" == *"::error::$other_dir/ is committed but script/Build.sol was not found"* ]]
}

@test "copy-artifacts ignores a src/generated it was not handed" {
  mkdir -p "$work/src/generated"

  run copy_artifacts_guard "$other_dir"

  [ "$status" -eq 0 ]
  [[ "$output" != *"::error::"* ]]
}

@test "frozen-snapshots reads the dir and runs the check from its own checkout, on the check's default root" {
  mkdir -p "$work/$generated/0_1_9"
  touch "$work/$generated/0_1_9/CloneFactory.sol"

  run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" == *"nix <run> <$rainix_static_ref> <--> <generated-dir>"* ]]
  [[ "$output" == *"nix <run> <$rainix_static_ref> <--> <snapshots-append-only> <--base> <origin/main>"* ]]
  [[ "$output" != *"<--root>"* ]]
}

@test "frozen-snapshots checks a record under the dir the binary names" {
  mkdir -p "$work/$other_dir/0_1_9"
  touch "$work/$other_dir/0_1_9/CloneFactory.sol"

  STUB_GENERATED_DIR="$other_dir" run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" != *"no generated record; skip"* ]]
  [[ "$output" == *"<snapshots-append-only>"* ]]
}

@test "frozen-snapshots skips a src/generated the binary does not name" {
  mkdir -p "$work/src/generated/0_1_9"
  touch "$work/src/generated/0_1_9/CloneFactory.sol"

  STUB_GENERATED_DIR="$other_dir" run run_gate

  [ "$status" -eq 0 ]
  [[ "$output" == *"no generated record; skip"* ]]
  [[ "$output" != *"<snapshots-append-only>"* ]]
}

@test "frozen-snapshots fails rather than skips when the lookup fails" {
  mkdir -p "$work/$generated/0_1_9"
  touch "$work/$generated/0_1_9/CloneFactory.sol"

  STUB_LOOKUP_FAILS=1 run run_gate

  [ "$status" -ne 0 ]
  [[ "$output" != *"skip"* ]]
  [[ "$output" != *"<snapshots-append-only>"* ]]
}

@test "snapshots-append-only defaults its root to the canonical directory" {
  cd "$work"
  git init -q -b main .
  git config user.email rainix@example.com
  git config user.name rainix
  mkdir -p "$generated/0_1_4"
  printf 'address constant A = address(1);\n' >"$generated/0_1_4/X.sol"
  git add -A
  git commit -qm base
  git checkout -qb branch
  printf 'address constant A = address(2);\n' >"$generated/0_1_4/X.sol"
  git commit -qam edit

  run rainix-static snapshots-append-only --base main

  [ "$status" -eq 1 ]
  [[ "$output" == *"modified frozen snapshot $generated/0_1_4/X.sol"* ]]
}

@test "release-guard defaults its root to the canonical directory" {
  cd "$work"
  git init -q -b main .
  git config user.email rainix@example.com
  git config user.name rainix
  printf '[external.package]\nversion = "0.1.0"\n' >foundry.toml
  mkdir -p "$generated/0_1_0" "$generated/candidate"
  printf 'address constant A = address(1);\n' >"$generated/0_1_0/X.sol"
  cp "$generated/0_1_0/X.sol" "$generated/candidate/X.sol"
  git add -A
  git commit -qm release

  run rainix-static release-guard --version 0.1.0

  [ "$status" -eq 0 ]
  [[ "$output" == *"$generated/0_1_0/ present and newest"* ]]
}
