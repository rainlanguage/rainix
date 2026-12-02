setup() {
  work="$(mktemp -d)"
  scratch="$(mktemp -d)"
  # An absolute path pins the compiler, so no version resolves over the network.
  solc="$(command -v solc-0.8.25)"

  mkdir -p "$work/src/lib" "$work/script" "$work/test/concrete"

  cat > "$work/foundry.toml" <<EOF
[profile.default]
src = 'src'
out = 'out'
libs = ['dependencies']
solc = "$solc"
EOF

  # The build config, its remappings and the tests are the consumer's, as in every org library.
  cat > "$work/.soldeerignore" <<'EOF'
/foundry.toml
/remappings.txt
/test
EOF

  cat > "$work/src/lib/LibThing.sol" <<'EOF'
// SPDX-License-Identifier: LicenseRef-DCL-1.0
pragma solidity ^0.8.25;

library LibThing {
    function one() internal pure returns (uint256) {
        return 1;
    }
}
EOF

  cat > "$work/test/concrete/Helper.sol" <<'EOF'
// SPDX-License-Identifier: LicenseRef-DCL-1.0
pragma solidity =0.8.25;

contract Helper {}
EOF

  # A published file importing an unpublished one.
  cat > "$work/script/Build.sol" <<'EOF'
// SPDX-License-Identifier: LicenseRef-DCL-1.0
pragma solidity =0.8.25;

import {LibThing} from "../src/lib/LibThing.sol";
import {Helper} from "../test/concrete/Helper.sol";

contract Build {
    function run() external returns (uint256) {
        new Helper();
        return LibThing.one();
    }
}
EOF
}

teardown() {
  rm -rf "$work" "$scratch"
}

@test "a published file importing an excluded path fails the build" {
  run rainix-static soldeer-package-build --root "$work" --scratch "$scratch"

  [ "$status" -eq 1 ]
  [[ "$output" == *"the package does not build as published"* ]]
  # Unresolvable only in the package, which a repo-side build cannot see.
  [[ "$output" == *"test/concrete/Helper.sol"* ]]
  [ -f "$work/src/lib/LibThing.sol" ]
}

@test "the same package builds once the imported file publishes too" {
  mkdir -p "$work/src/concrete"
  mv "$work/test/concrete/Helper.sol" "$work/src/concrete/Helper.sol"
  sed -i 's#"../test/concrete/Helper.sol"#"../src/concrete/Helper.sol"#' "$work/script/Build.sol"

  run rainix-static soldeer-package-build --root "$work" --scratch "$scratch"

  [ "$status" -eq 0 ]
  [[ "$output" == *"clean — the package builds as published"* ]]
  [[ "$output" == *"3 Solidity files"* ]]
}

@test "the scratch tree carries the build config the package does not ship" {
  mkdir -p "$work/src/concrete"
  mv "$work/test/concrete/Helper.sol" "$work/src/concrete/Helper.sol"
  sed -i 's#"../test/concrete/Helper.sol"#"../src/concrete/Helper.sol"#' "$work/script/Build.sol"
  printf 'some-remapping/=dependencies/some-remapping/\n' > "$work/remappings.txt"

  run rainix-static soldeer-package-build --root "$work" --scratch "$scratch"

  [ "$status" -eq 0 ]
  # A clean run removes the scratch tree, so fail a re-run to inspect it.
  printf 'import {Nope} from "./Nope.sol";\n' >> "$work/src/lib/LibThing.sol"
  run rainix-static soldeer-package-build --root "$work" --scratch "$scratch"
  [ "$status" -eq 1 ]
  [ -f "$scratch/src/lib/LibThing.sol" ]
  [ ! -d "$scratch/test" ]
  run cat "$scratch/foundry.toml"
  [[ "$output" == *"solc = \"$solc\""* ]]
  run cat "$scratch/remappings.txt"
  [[ "$output" == *"some-remapping/=dependencies/some-remapping/"* ]]
}

@test "a repo without .soldeerignore is skipped rather than built" {
  rm "$work/.soldeerignore"

  run rainix-static soldeer-package-build --root "$work" --scratch "$scratch"

  [ "$status" -eq 0 ]
  [[ "$output" == *"has no .soldeerignore, so the published tree is the repo tree"* ]]
  [[ "$output" == *"skipping"* ]]
  [ -d "$scratch" ] && [ -z "$(ls -A "$scratch")" ]
}
