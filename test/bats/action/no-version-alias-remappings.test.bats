setup() {
  repo_root="$BATS_TEST_DIRNAME/../../.."
  action="$repo_root/.github/actions/no-version-alias-remappings/action.yml"
  action_script="$(yq -r '.runs.steps[0].run' "$action")"
}

run_action() {
  GITHUB_ACTION_PATH="$repo_root/.github/actions/no-version-alias-remappings" \
    ACTION_SCRIPT="$action_script" \
    bash -c '
      nix() {
        printf "nix"
        printf " <%s>" "$@"
        printf "\n"
      }
      export -f nix
      bash -c "$ACTION_SCRIPT"
    '
}

@test "the action runs the check over the checkout root" {
  run run_action

  [ "$status" -eq 0 ]
  [[ "$output" == *"#rainix-static> <--> <no-version-alias-remappings> <.>" ]]
}
