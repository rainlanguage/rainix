setup() {
  workflow="$BATS_TEST_DIRNAME/../../../.github/workflows/rainix-tag-release.yaml"
}

step_line() {
  yq -o=json -I=0 '.jobs.release.steps[]' "$workflow" | grep -n -F -- "$1" | head -1 | cut -d: -f1
}

@test "tag-release installs staged config after the regeneration and before the publish guard" {
  local codegen install guard
  codegen="$(step_line 'forge script ./script/Build.sol')"
  install="$(step_line 'rainlanguage/rainix/.github/actions/install-staged-config@main')"
  guard="$(step_line 'rainix-static release-guard')"
  [ -n "$codegen" ] && [ -n "$install" ] && [ -n "$guard" ]
  [ "$codegen" -lt "$install" ]
  [ "$install" -lt "$guard" ]
}
