//! `no-version-alias-remappings` — fail if a remapping maps one version of a
//! soldeer package onto another version of the same package.

use std::path::Path;

/// Soldeer installs each dependency at `dependencies/<package>-<version>/`, and
/// imports name the versioned directory (`rain-deploy-0.1.47/src/…`). A
/// remapping `rain-deploy-0.1.37/=dependencies/rain-deploy-0.1.47/` makes code
/// written against 0.1.37 compile against 0.1.47 while still claiming 0.1.37:
/// the build passes on bytes nobody pinned. The fix is upstream: the package
/// importing the old version releases against the new one.
///
/// Reads the `remappings` array of `foundry.toml` and each line of
/// `remappings.txt`, whichever exist. A remapping is an alias when its key
/// begins `<package>-<version>/` and its target contains
/// `<package>-<other version>/` for the same package. Returns the offender
/// report lines, empty meaning clean; `Err` when a present file is unreadable.
pub(crate) fn check(dir: &Path) -> Result<Vec<String>, String> {
    let mut offenders = Vec::new();
    for (file, entries) in [
        (
            "foundry.toml",
            read(dir, "foundry.toml")?.map(|t| foundry_remappings(&t)),
        ),
        (
            "remappings.txt",
            read(dir, "remappings.txt")?.map(|t| txt_remappings(&t)),
        ),
    ] {
        for entry in entries.unwrap_or_default() {
            if is_version_alias(&entry) {
                offenders.push(format!("  {file}: \"{entry}\""));
            }
        }
    }
    if !offenders.is_empty() {
        offenders.insert(
            0,
            "Remappings alias one version of a package onto another; release the importing package against the pinned version instead:"
                .to_string(),
        );
    }
    Ok(offenders)
}

fn read(dir: &Path, name: &str) -> Result<Option<String>, String> {
    let path = dir.join(name);
    if !path.exists() {
        return Ok(None);
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("cannot read {name}: {e}"))
}

/// The quoted strings of every `remappings = [ … ]` array, comments skipped.
fn foundry_remappings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        if !inside {
            if let Some(rest) = code.strip_prefix("remappings") {
                if let Some(rest) = rest.trim_start().strip_prefix('=') {
                    if rest.trim_start().starts_with('[') {
                        inside = true;
                        out.extend(quoted(rest));
                        if rest.contains(']') {
                            inside = false;
                        }
                    }
                }
            }
            continue;
        }
        out.extend(quoted(code));
        if code.contains(']') {
            inside = false;
        }
    }
    out
}

/// Each non-empty, non-comment line.
fn txt_remappings(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// The contents of each `"…"` in `s`.
fn quoted(s: &str) -> Vec<String> {
    s.split('"').skip(1).step_by(2).map(String::from).collect()
}

/// `(package, version)` when `segment` is `<package>-<major>.<minor>.<patch>…`.
fn versioned(segment: &str) -> Option<(&str, &str)> {
    let mut search = segment;
    let mut offset = 0;
    while let Some(i) = search.find('-') {
        let at = offset + i;
        let version = &segment[at + 1..];
        let mut parts = version.splitn(3, '.');
        let numeric = |p: Option<&str>| {
            p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        };
        let (a, b) = (parts.next(), parts.next());
        let c = parts.next().map(|p| {
            p.split(|ch: char| !ch.is_ascii_digit())
                .next()
                .unwrap_or("")
        });
        if at > 0 && numeric(a) && numeric(b) && numeric(c) {
            return Some((&segment[..at], version));
        }
        search = &search[i + 1..];
        offset = at + 1;
    }
    None
}

fn is_version_alias(entry: &str) -> bool {
    let Some((key, target)) = entry.split_once('=') else {
        return false;
    };
    let key = key.rsplit(':').next().unwrap_or(key);
    let Some((package, version)) = key.split('/').next().and_then(versioned) else {
        return false;
    };
    target
        .split('/')
        .filter_map(versioned)
        .any(|(p, v)| p == package && v != version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nvar-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in files {
            std::fs::write(dir.join(name), body).unwrap();
        }
        dir
    }

    #[test]
    fn same_package_other_version_is_an_alias() {
        assert!(is_version_alias(
            "rain-deploy-0.1.37/=dependencies/rain-deploy-0.1.47/"
        ));
        assert!(is_version_alias(
            "rain-factory-0.2.18/=dependencies/rain-factory-0.2.21/src/"
        ));
    }

    #[test]
    fn same_version_is_not_an_alias() {
        assert!(!is_version_alias(
            "rainlang-0.2.42/=dependencies/rainlang-0.2.42/"
        ));
    }

    #[test]
    fn unversioned_key_is_not_an_alias() {
        assert!(!is_version_alias(
            "@openzeppelin/contracts/=dependencies/@openzeppelin-contracts-5.7.0/"
        ));
    }

    #[test]
    fn other_package_is_not_an_alias() {
        // `rain-deploy` against `rain-deploy-x`: a different package that shares a prefix.
        assert!(!is_version_alias(
            "rain-deploy-0.1.37/=dependencies/rain-deploy-x-0.1.47/"
        ));
    }

    #[test]
    fn context_prefix_is_ignored() {
        assert!(is_version_alias(
            "src/:rain-deploy-0.1.37/=dependencies/rain-deploy-0.1.47/"
        ));
    }

    #[test]
    fn versioned_splits_the_last_package_dash_before_a_version() {
        assert_eq!(
            versioned("rain-math-float-deploy-0.1.13"),
            Some(("rain-math-float-deploy", "0.1.13"))
        );
        assert_eq!(
            versioned("safe-global-safe-smart-account-1.4.1-3"),
            Some(("safe-global-safe-smart-account", "1.4.1-3"))
        );
        assert_eq!(versioned("forge-std"), None);
        assert_eq!(versioned("dependencies"), None);
    }

    #[test]
    fn reads_foundry_toml_multiline_with_comments() {
        let dir = tmp(&[(
            "foundry.toml",
            "[profile.default]\nremappings = [\n  # bridge\n  \"@openzeppelin/contracts/=dependencies/@openzeppelin-contracts-5.7.0/\",\n  \"rain-deploy-0.1.37/=dependencies/rain-deploy-0.1.47/\",\n]\n",
        )]);
        let out = check(&dir).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[1],
            "  foundry.toml: \"rain-deploy-0.1.37/=dependencies/rain-deploy-0.1.47/\""
        );
    }

    #[test]
    fn reads_foundry_toml_single_line() {
        let dir = tmp(&[(
            "foundry.toml",
            "remappings = [\"a-1.0.0/=dependencies/a-2.0.0/\"]\n",
        )]);
        assert_eq!(check(&dir).unwrap().len(), 2);
    }

    #[test]
    fn reads_remappings_txt() {
        let dir = tmp(&[(
            "remappings.txt",
            "rainlang-0.2.42/=dependencies/rainlang-0.2.42/\n# c\nrain-factory-0.2.18/=dependencies/rain-factory-0.2.21/\n",
        )]);
        let out = check(&dir).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[1],
            "  remappings.txt: \"rain-factory-0.2.18/=dependencies/rain-factory-0.2.21/\""
        );
    }

    #[test]
    fn clean_and_absent_files_pass() {
        assert!(check(&tmp(&[])).unwrap().is_empty());
        let dir = tmp(&[
            (
                "foundry.toml",
                "remappings = [\"x-1.0.0/=dependencies/x-1.0.0/\"]\n",
            ),
            (
                "remappings.txt",
                "forge-std-1.17.0/=dependencies/forge-std-1.17.0/\n",
            ),
        ]);
        assert!(check(&dir).unwrap().is_empty());
    }

    #[test]
    fn reports_under_the_header() {
        let dir = tmp(&[("remappings.txt", "a-1.0.0/=dependencies/a-2.0.0/\n")]);
        assert_eq!(
            check(&dir).unwrap(),
            vec![
                "Remappings alias one version of a package onto another; release the importing package against the pinned version instead:".to_string(),
                "  remappings.txt: \"a-1.0.0/=dependencies/a-2.0.0/\"".to_string(),
            ]
        );
    }

    #[test]
    fn commented_out_foundry_entries_are_ignored() {
        let dir = tmp(&[(
            "foundry.toml",
            "remappings = [\n  # \"a-1.0.0/=dependencies/a-2.0.0/\",\n  \"b-1.0.0/=dependencies/b-1.0.0/\", # \"c-1.0.0/=dependencies/c-2.0.0/\"\n]\n",
        )]);
        assert!(check(&dir).unwrap().is_empty());
    }

    #[test]
    fn quoted_strings_outside_remappings_are_ignored() {
        let alias = "\"a-1.0.0/=dependencies/a-2.0.0/\"";
        for body in [
            format!("libs = [{alias}]\nremappings = [\n  \"b-1.0.0/=dependencies/b-1.0.0/\",\n]\nother = [{alias}]\n"),
            format!("remappings = [\"b-1.0.0/=dependencies/b-1.0.0/\"]\nother = [\n  {alias},\n]\n"),
        ] {
            let dir = tmp(&[("foundry.toml", &body)]);
            assert!(check(&dir).unwrap().is_empty(), "{body}");
        }
    }

    #[test]
    fn versioned_needs_a_package_and_three_nonempty_parts() {
        assert_eq!(versioned("-1.0.0"), None);
        assert_eq!(versioned("a-1..0"), None);
        assert_eq!(versioned("a-.1.0"), None);
    }

    #[test]
    fn an_entry_without_equals_is_not_a_remapping() {
        assert!(!is_version_alias("a-1.0.0/dependencies/a-2.0.0/"));
    }
}
