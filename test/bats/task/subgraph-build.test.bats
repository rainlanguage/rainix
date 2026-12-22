  [[ "$output" != *"/bin/forge build"* ]]
setup() {
  cd test/fixture || exit
  rm -rf subgraph/generated subgraph/build subgraph/node_modules
}

@test "subgraph-build should codegen and compile subgraph" {
  run subgraph-build
  [ "$status" -eq 0 ]
  [[ "$output" == *"Types generated successfully"* ]]
  [[ "$output" == *"Build completed"* ]]
  [ -f subgraph/generated/schema.ts ]
  [ -f subgraph/build/subgraph.yaml ]
}

# A subgraph whose data sources differ per network: manifests/<network>.yaml,
# no networks.json. mainnet's manifest has two data sources, the case one
# networks.json address per network cannot express.
@test "subgraph-build builds each manifest of a manifests subgraph" {
  rm -rf manifests-subgraph/generated manifests-subgraph/build manifests-subgraph/node_modules
  SUBGRAPH_DIR=manifests-subgraph run subgraph-build
  [ "$status" -eq 0 ]
  [[ "$output" == *"Building subgraph for mainnet"* ]]
  [[ "$output" == *"Building subgraph for sepolia"* ]]
  [[ "$output" != *"--network"* ]]
  [ "$(grep -c "Build completed" <<<"$output")" -eq 2 ]
  [ -f manifests-subgraph/generated/schema.ts ]
}

@test "subgraph-build refuses a SUBGRAPH_DIR that is not a path of plain names" {
  SUBGRAPH_DIR=../x run subgraph-build
  [ "$status" -ne 0 ]
  [[ "$output" == *"not a path of plain directory names"* ]]
  # Refused before anything is built.
  [[ "$output" != *"/bin/forge build"* ]]
}

@test "subgraph-build installs a repo's locked soldeer dependencies before forge build" {
  [ -f soldeer.lock ]
  run subgraph-build
  [ "$status" -eq 0 ]
  [ "$(grep -c '/bin/forge soldeer install$' <<<"$output")" -eq 1 ]
  [ "$(grep -c '/bin/forge build$' <<<"$output")" -eq 1 ]
  install_at="$(grep -n '/bin/forge soldeer install$' <<<"$output" | cut -d: -f1)"
  build_at="$(grep -n '/bin/forge build$' <<<"$output" | cut -d: -f1)"
  [ "$install_at" -lt "$build_at" ]
}

@test "subgraph-build does not run soldeer install in a repo without soldeer.lock" {
  repo="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$repo/subgraph"
  cp -r foundry.toml src "$repo/"
  (cd subgraph && cp -r package.json package-lock.json networks.json schema.graphql subgraph.yaml src "$repo/subgraph/")
  cd "$repo"
  run subgraph-build
  [ "$status" -eq 0 ]
  [[ "$output" != *"soldeer install"* ]]
  [ "$(grep -c '/bin/forge build$' <<<"$output")" -eq 1 ]
  [[ "$output" == *"Build completed"* ]]
}
