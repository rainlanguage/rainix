//! `no-cross-repo-candidates` — fail if a Solidity file imports another
//! package's `src/generated/candidate/` pins.

use std::path::Path;

const ROOTS: [&str; 3] = ["src", "script", "test"];
const CANDIDATE: &str = "src/generated/candidate/";

/// A package's `src/generated/candidate/` moves with its source, so importing
/// it through a soldeer dependency path pins nothing; the frozen `<tag>/` dir
/// is the import. Same-repo candidate imports are not this check's concern.
///
/// Scans every `.sol` under `src/`, `script/` and `test/`. Returns the
/// offender report lines, empty meaning clean; `Err` when a file or directory
/// is unreadable.
pub(crate) fn check(dir: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for root in ROOTS {
        let path = dir.join(root);
        if path.is_dir() {
            walk(dir, &path, &mut files)?;
        }
    }
    files.sort();
    let mut offenders = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(dir.join(&file))
            .map_err(|e| format!("cannot read {file}: {e}"))?;
        for (line, path) in imports(&text) {
            if is_cross_repo_candidate(&path) {
                offenders.push(format!("  {file}:{line}: {path}"));
            }
        }
    }
    if !offenders.is_empty() {
        offenders.insert(
            0,
            "Imports of another package's rolling candidate pins; import its frozen <tag>/ dir instead:"
                .to_string(),
        );
    }
    Ok(offenders)
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            walk(base, &path, out)?;
        } else if name.ends_with(".sol") {
            let rel = path.strip_prefix(base).unwrap_or(&path);
            out.push(rel.to_string_lossy().into_owned());
        }
    }
    Ok(())
}

fn is_cross_repo_candidate(path: &str) -> bool {
    let rest = if let Some(rest) = path.strip_prefix("dependencies/") {
        match rest.split_once('/') {
            Some((_, rest)) => rest,
            None => return false,
        }
    } else {
        match path.split_once('/') {
            Some((first, rest)) if is_versioned(first) => rest,
            _ => return false,
        }
    };
    rest.starts_with(CANDIDATE)
}

/// `<name>-<major>.<minor>.<patch>[-pre][+build]`.
fn is_versioned(segment: &str) -> bool {
    segment
        .match_indices('-')
        .any(|(i, _)| i > 0 && is_semver(&segment[i + 1..]))
}

fn is_semver(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The path of every `import` directive with the 1-based line its literal
/// starts on. Comments and string literals elsewhere are skipped.
fn imports(text: &str) -> Vec<(usize, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut in_import = false;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i += 2;
            while i < b.len() && !b[i..].starts_with(b"*/") {
                if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
        } else if c == b'"' || c == b'\'' {
            let start_line = line;
            let start = i + 1;
            i += 1;
            while i < b.len() && b[i] != c {
                if b[i] == b'\\' {
                    i += 1;
                } else if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            if in_import {
                out.push((start_line, text[start..i.min(b.len())].to_string()));
                in_import = false;
            }
            i += 1;
        } else if c == b';' {
            in_import = false;
            i += 1;
        } else if is_ident(c) {
            let start = i;
            while i < b.len() && is_ident(b[i]) {
                i += 1;
            }
            if &text[start..i] == "import" {
                in_import = true;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "no-cross-repo-candidates-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn add(d: &Path, rel: &str, body: &str) {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn multi_line_dependency_candidate_import_fails_with_line() {
        let d = tmp();
        add(
            &d,
            "script/Deploy.sol",
            "pragma solidity =0.8.25;\n\nimport {\n    A\n} from \"rain-factory-deploy-0.2.19/src/generated/candidate/CloneFactory.sol\";\n",
        );
        assert_eq!(
            check(&d).unwrap()[1..],
            ["  script/Deploy.sol:5: rain-factory-deploy-0.2.19/src/generated/candidate/CloneFactory.sol"]
        );
    }

    #[test]
    fn dependencies_prefixed_candidate_import_fails() {
        let d = tmp();
        add(
            &d,
            "test/A.t.sol",
            "import \"dependencies/foo-1.2.3-rc.1/src/generated/candidate/X.sol\";\n",
        );
        assert_eq!(check(&d).unwrap().len(), 2);
    }

    #[test]
    fn frozen_same_repo_and_commented_imports_pass() {
        let d = tmp();
        add(
            &d,
            "src/A.sol",
            "import {A} from \"rain-factory-deploy-0.2.19/src/generated/0_2_5/CloneFactory.sol\";\n\
             import {B} from \"../src/generated/candidate/B.sol\";\n\
             import {C} from \"src/generated/candidate/C.sol\";\n\
             // import \"foo-1.0.0/src/generated/candidate/X.sol\";\n\
             /* import \"foo-1.0.0/src/generated/candidate/X.sol\"; */\n\
             string constant S = \"foo-1.0.0/src/generated/candidate/X.sol\";\n",
        );
        add(
            &d,
            "dependencies/foo-1.0.0/src/Y.sol",
            "import \"bar-1.0.0/src/generated/candidate/X.sol\";\n",
        );
        assert!(check(&d).unwrap().is_empty());
    }

    #[test]
    fn nested_lib_dir_is_scanned() {
        let d = tmp();
        add(
            &d,
            "src/lib/X.sol",
            "import \"foo-1.0.0/src/generated/candidate/X.sol\";\n",
        );
        assert_eq!(check(&d).unwrap().len(), 2);
    }

    #[test]
    fn unversioned_first_segment_is_not_a_dependency() {
        assert!(!is_cross_repo_candidate(
            "forge-std/src/generated/candidate/X.sol"
        ));
        assert!(!is_cross_repo_candidate(
            "foo-1.0/src/generated/candidate/X.sol"
        ));
        assert!(is_cross_repo_candidate(
            "foo-bar-10.0.1/src/generated/candidate/X.sol"
        ));
    }
}
