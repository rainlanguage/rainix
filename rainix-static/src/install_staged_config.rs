use std::path::Path;

pub(crate) const STAGED_DIR: &str = ".staged-config";

/// Foundry refuses a cheatcode write to the root `foundry.toml`, so a generated
/// block marked there can only be refreshed through the staging dir.
pub(crate) const GENERATED_MARKER: &str = "# rain-deploy:generated:";

pub(crate) fn stages_config(root: &Path) -> Result<bool, String> {
    match std::fs::read_to_string(root.join("foundry.toml")) {
        Ok(text) => Ok(text.contains(GENERATED_MARKER)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("failed to read foundry.toml: {e}")),
    }
}

/// Copies every staged file onto the root file of the same name, then removes
/// the dir. Every entry is validated before any copy, so a refusal installs
/// nothing and leaves the dir in place. Returns the installed names.
pub(crate) fn install(root: &Path) -> Result<Vec<String>, String> {
    let staged = root.join(STAGED_DIR);
    match std::fs::symlink_metadata(&staged) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if stages_config(root)? {
                return Err(format!(
                    "{STAGED_DIR}/ does not exist, but foundry.toml has generated blocks only it \
                     can refresh. forge script ./script/Build.sol stages the generated config \
                     there; it did not run, or it wrote nothing."
                ));
            }
            return Ok(Vec::new());
        }
        Err(e) => return Err(format!("failed to read {STAGED_DIR}/: {e}")),
        Ok(md) if !md.is_dir() => {
            return Err(format!(
                "{STAGED_DIR} is not a directory. The codegen stages the generated config \
                 there, one flat file per root file it replaces."
            ))
        }
        Ok(_) => {}
    }
    let mut entries = Vec::new();
    for entry in
        std::fs::read_dir(&staged).map_err(|e| format!("failed to read {STAGED_DIR}/: {e}"))?
    {
        let entry = entry.map_err(|e| format!("failed to read {STAGED_DIR}/: {e}"))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("failed to stat {}: {e}", entry.path().display()))?;
        entries.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if !entries.iter().any(|(_, kind)| kind.is_file()) {
        return Err(format!(
            "{STAGED_DIR}/ holds no files. forge script ./script/Build.sol stages the \
             generated config there; it wrote nothing."
        ));
    }
    let mut names = Vec::new();
    for (name, kind) in entries {
        if !kind.is_file() {
            return Err(format!(
                "{STAGED_DIR}/{name} is not a regular file, so it would never be installed."
            ));
        }
        match std::fs::symlink_metadata(root.join(&name)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "{STAGED_DIR}/{name} names no file at the repo root. Installing it would \
                     write an untracked file and leave the real one stale."
                ))
            }
            Err(e) => return Err(format!("failed to stat {name}: {e}")),
            Ok(md) if md.file_type().is_symlink() => {
                return Err(format!(
                    "{name} at the repo root is a symlink; installing over it would write \
                     outside the repo."
                ))
            }
            Ok(md) if !md.is_file() => {
                return Err(format!(
                    "{name} at the repo root is not a regular file, so {STAGED_DIR}/{name} \
                     cannot be installed over it."
                ))
            }
            Ok(_) => {}
        }
        names.push(name);
    }
    for name in &names {
        std::fs::copy(staged.join(name), root.join(name))
            .map_err(|e| format!("failed to install {STAGED_DIR}/{name}: {e}"))?;
    }
    std::fs::remove_dir_all(&staged).map_err(|e| format!("failed to remove {STAGED_DIR}/: {e}"))?;
    Ok(names)
}

pub(crate) fn run(root: &Path) {
    match install(root) {
        Err(e) => crate::fail(&format!("install-staged-config: {e}")),
        Ok(names) if names.is_empty() => {
            println!("install-staged-config: nothing staged and nothing to stage")
        }
        Ok(names) => println!(
            "install-staged-config: installed {} from {STAGED_DIR}/",
            names.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    fn repo(staged: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "rainix-static-install-staged-config-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(root.join(STAGED_DIR)).unwrap();
        std::fs::write(root.join("foundry.toml"), "committed foundry\n").unwrap();
        std::fs::write(root.join(".env.example"), "committed env\n").unwrap();
        for (name, body) in staged {
            std::fs::write(root.join(STAGED_DIR).join(name), body).unwrap();
        }
        root
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn an_absent_staging_dir_with_generated_blocks_is_refused() {
        let root = repo(&[]);
        std::fs::remove_dir(root.join(STAGED_DIR)).unwrap();
        std::fs::write(root.join("foundry.toml"), format!("{GENERATED_MARKER}x\n")).unwrap();
        let err = install(&root).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn a_file_at_the_staging_path_is_refused() {
        let root = repo(&[]);
        std::fs::remove_dir(root.join(STAGED_DIR)).unwrap();
        std::fs::write(root.join(STAGED_DIR), "not a dir\n").unwrap();
        let err = install(&root).unwrap_err();
        assert!(err.contains("is not a directory"), "{err}");
    }

    #[test]
    fn a_symlink_at_the_staging_path_is_refused() {
        let root = repo(&[("foundry.toml", "generated foundry\n")]);
        std::fs::rename(root.join(STAGED_DIR), root.join("elsewhere")).unwrap();
        symlink(root.join("elsewhere"), root.join(STAGED_DIR)).unwrap();
        let err = install(&root).unwrap_err();
        assert!(err.contains("is not a directory"), "{err}");
        assert_eq!(read(root.join("foundry.toml")), "committed foundry\n");
    }

    #[test]
    fn a_staged_subdirectory_is_refused() {
        let root = repo(&[("foundry.toml", "generated foundry\n")]);
        std::fs::create_dir(root.join(STAGED_DIR).join("nested")).unwrap();
        let err = install(&root).unwrap_err();
        assert!(err.contains("nested is not a regular file"), "{err}");
    }

    #[test]
    fn a_staged_symlink_is_refused() {
        let root = repo(&[("foundry.toml", "generated foundry\n")]);
        symlink(
            root.join("foundry.toml"),
            root.join(STAGED_DIR).join(".env.example"),
        )
        .unwrap();
        let err = install(&root).unwrap_err();
        assert!(err.contains(".env.example is not a regular file"), "{err}");
    }

    #[test]
    fn a_staged_name_with_no_root_file_is_refused() {
        let root = repo(&[("foundry.tml", "generated foundry\n")]);
        let err = install(&root).unwrap_err();
        assert!(
            err.contains("foundry.tml names no file at the repo root"),
            "{err}"
        );
        assert!(!root.join("foundry.tml").exists());
    }

    #[test]
    fn a_symlinked_destination_is_refused() {
        let root = repo(&[("foundry.toml", "generated foundry\n")]);
        let outside = root.join("outside.toml");
        std::fs::rename(root.join("foundry.toml"), &outside).unwrap();
        symlink(&outside, root.join("foundry.toml")).unwrap();
        let err = install(&root).unwrap_err();
        assert!(
            err.contains("foundry.toml at the repo root is a symlink"),
            "{err}"
        );
        assert_eq!(read(outside), "committed foundry\n");
    }

    #[test]
    fn a_directory_destination_is_refused() {
        let root = repo(&[("generated", "generated\n")]);
        std::fs::create_dir(root.join("generated")).unwrap();
        let err = install(&root).unwrap_err();
        assert!(
            err.contains("generated at the repo root is not a regular file"),
            "{err}"
        );
    }

    #[test]
    fn a_refusal_installs_nothing_and_keeps_the_staging_dir() {
        let root = repo(&[
            (".env.example", "generated env\n"),
            ("foundry.tml", "generated foundry\n"),
        ]);
        install(&root).unwrap_err();
        assert_eq!(read(root.join(".env.example")), "committed env\n");
        assert!(root.join(STAGED_DIR).join(".env.example").is_file());
    }
}
