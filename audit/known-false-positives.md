# Known false positives

Mutants that survive because no input can tell the mutated code from the
original.

| Mutant                                    | Site                                                                    | Why it is equivalent                                                                             |
| ----------------------------------------- | ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| M12: empty `remappings.txt` lines kept    | `no_version_alias_remappings.rs` `txt_remappings` `!l.is_empty()`       | An empty entry has no `=`, so `is_version_alias` returns false.                                  |
| M13: `remappings.txt` comment lines kept  | `no_version_alias_remappings.rs` `txt_remappings` `!l.starts_with('#')` | A comment's first key segment starts with `#`, so its package never equals the target's.         |
| M15: `quoted()` keeps text between quotes | `no_version_alias_remappings.rs` `quoted` `.step_by(2)`                 | Between quoted array items valid TOML holds only commas and whitespace, which never contain `=`. |
