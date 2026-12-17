// rainix-static — general rainix tooling as subcommands (rainlanguage/rainix#255).
// Houses org-wide static checks AND the CI release-tooling that would otherwise be
// inline bash or Python in a workflow. Per the "tooling is Rust" rule (CLAUDE.md),
// logic — hashing, JSON parsing, version math, content gates — lives here as one
// testable binary; workflows only orchestrate it. Each subcommand is its own
// module: static checks in `no_submodules`, CI release tooling in `soldeer_gate`.
//
// Static checks print their offenders and exit nonzero on failure ("<name>: clean"
// otherwise). Tooling subcommands print machine outputs (key=value lines) to the
// file named by --github-output, or to stdout when it is omitted.
//
// Usage: rainix-static <subcommand> [args]
// Subcommands:
//   no-submodules [dir]
//       fail if the repo vendors git submodules.
//   env-ignored [dir]
//       fail unless the repo's own committed .gitignore ignores .env (per
//       `git check-ignore`; global excludes and .git/info/exclude do not
//       count) and no file named .env is tracked.
//   no-script-candidates [build-info-dir]
//       fail if a script/**/*.s.sol resolves to a *_CANDIDATE* declaration.
//   relative-src-imports [dir]
//       fail if a tracked src/**/*.sol imports through a path whose first segment
//       is an entry of the repo root (src/, test/, dependencies/, ...): the
//       published package resolves it against the consumer's root. Root
//       entries are read from disk (dependencies/ is gitignored), so run it
//       after `forge soldeer install`. Outside a git repo it is an error.
//   no-cross-repo-candidates [dir]
//       fail if a .sol under src/, script/ or test/ imports another package's
//       src/generated/candidate/ through a soldeer dependency path.
//   no-version-alias-remappings [dir]
//       fail if a foundry.toml `remappings` entry or remappings.txt line maps
//       `<package>-<version>/` onto another version of the same package.
//   agent-context-cap [dir]
//       fail if the agent context the repo loads at the START of every session
//       exceeds the byte cap — it is in the window on every turn whether the
//       turn needs it or not, so its size taxes all work done in the repo. The
//       total is CLAUDE.md (or .claude/CLAUDE.md), plus everything they pull in
//       transitively via @path imports, plus every .claude/rules/**.md without
//       `paths:` frontmatter. On-demand context is NOT charged: path-scoped
//       rules, subdirectory CLAUDE.md, CLAUDE.local.md. Prints the per-file
//       breakdown on failure. The cap is a floor-only ratchet that may only
//       ever be lowered. A repo with no agent context passes.
//   comment-loc-cap [--root <dir>] [--paths <dirs> | --bucket <dirs>...]
//       fail if, summed over every tracked source file in a BUCKET, comment
//       lines exceed twice the code lines. Each bucket is capped on its own,
//       so a code-heavy test tree cannot pay for prose in src. Buckets are
//       `src .github` and `test` by default; `--bucket`, repeated, replaces
//       them, and `--paths` is the one-bucket spelling. Paths within a bucket
//       are whitespace or comma separated. A bucket the caller named must
//       select a file; a default one that selects none is skipped unless no
//       bucket counted anything. Strict: equal passes. Blank lines
//       count as neither; a line with any code on it is code, even with a
//       trailing comment. Syntax by extension: `//` and `/* */` for
//       .sol/.rs/.ts/.js, `#` for .sh/.toml/.yaml, both for .nix; other
//       extensions are not counted, nor is any file under a directory
//       named `deprecated`. On failure prints the totals and every
//       file with both counts. A path set that selects no counted file is
//       an error, not a pass.
//   prompt-cap --paths <globs> --cap <bytes> [--root <dir>]
//       the same check as agent-context-cap, over the prompt files a repo
//       points it at: a prompt is read whole at launch and re-read on every
//       turn of the run, so its bytes are paid per turn. The cap is on the
//       TOTAL over the matched glob (a per-file cap is evaded by splitting the
//       file), and any repo file a prompt NAMES is charged with it — one hop,
//       since telling the agent to read a file loads it, while what that file
//       mentions is nobody's instruction.
//       Nothing is stripped: a shell script reads the bytes on disk. Which
//       files are prompts and what they may weigh is per-repo, so both are an
//       input, and a glob matching nothing is an error rather than a pass.
//   codegen-declaration mark --state <file> [--root <dir>]
//   codegen-declaration verify --state <file> --log <file> [--root <dir>]
//       fail if a codegen hook declared a generated path that was then not
//       written. Re-running the generators and diffing proves the committed
//       CONTENT is current but is blind to a generator that has STOPPED
//       emitting a file, and only the generator knows which paths it owns
//       rather than deliberately leaves frozen. Hooks declare
//       `rainix-codegen owns <path>` on stdout, teed into the log. Writes are
//       observed, not declared: `mark` records tracked files' mtimes before
//       the first hook and `verify` counts a moved mtime as written. A repo
//       declaring nothing passes.
//   install-staged-config [--root <dir>]
//       install what `forge script ./script/Build.sol` staged in .staged-config/
//       onto the root files of the same names, then remove the dir. Missing
//       fails when foundry.toml carries rain-deploy generated markers; empty
//       always fails. Semantics: install_staged_config.rs.
//   snapshots-append-only [--base <ref>] [--root <dir>]
//       fail unless every existing per-tag deploy-pin snapshot under
//       <root>/<tag>/ (default root src/generated, base origin/main) survives
//       verbatim as the start of a HEAD file in the same tag dir, at its own
//       path or a path the branch added (a rename). A release ADDS a new
//       <tag>, never edits an existing one. Needs the base ref
//       fetched with history (fetch-depth: 0 + `git fetch origin <base>`).
//   mutation-ledger [--root <dir>] [--path <file>]
//       fail if the adversarial-mutation-test skill's committed run record,
//       audit/mutation-test-scans.json, is not a well-formed ledger or names a
//       commit this history does not contain. The record is appended BY HAND
//       and is read as evidence by two automated consumers (the audit skill's
//       Pass-2 gate and rain-org-health's roh-scan), neither of which validates
//       it. Shape: a non-empty JSON array of run objects, each with a
//       YYYY-MM-DDTHH:MM:SSZ timestamp, a 40-char lowercase-hex commit, the
//       tool literal, a scope and a summary object (testsAfterCommit and
//       skillVersion are checked when written and never required). Ancestry:
//       every recorded SHA must be an ancestor of HEAD, since one that is not
//       mis-bases every later "what changed since the last run" comparison.
//       Needs full history — a shallow checkout is refused, not answered.
//       A repo with no ledger passes.
//   ci-gate [--timeout-secs N] [--poll-secs N] [--grace-secs N]
//       Publish gate on the gated commit's own CI: exit 0 only when every
//       other workflow run on GITHUB_SHA is green and the discovery grace
//       has elapsed; red, no-other-CI past the grace, and the deadline all
//       fail loudly (semantics: ci_gate.rs module doc). Defaults: timeout
//       7200, poll 30 (minimum 1), grace 120. Needs GITHUB_REPOSITORY /
//       GITHUB_SHA / GITHUB_RUN_ID / GITHUB_TOKEN (`actions: read`) and
//       curl on PATH.
//   soldeer-gate --package <name> [--github-output <file>]
//       Soldeer content gate: compare the normalized content of what
//       `forge soldeer push --dry-run` would upload against the newest published
//       revision (foundry.toml's `[external.package]` / legacy `[package]`
//       release-metadata section is excluded from the hash), derive the publish
//       version as max(patch_bump(newest published), newest `next-v<x.y.z>`
//       intent tag merged into HEAD) under semver ordering — a first publish
//       requires an intent tag — and emit changed / version. Needs a full-depth
//       checkout with tags; runs inside sol-shell, so `forge`, `curl` and `git`
//       are on PATH.
//   rpc-preflight [--root <dir>] [--github-env <file>] [--samples N]
//                 [--timeout N] [--burst N] [--no-archive]
//       Pick a working fork RPC endpoint per network and export it as
//       <NETWORK>_RPC_URL, so a dead upstream (quota, pruning node, gone host)
//       fails over instead of reddening every suite in the org. Candidates come
//       from the RAINIX_RPC_SECRET_<NET> / RAINIX_RPC_VARS_<NET> env vars merged
//       with hardcoded public archive defaults. Never prints a candidate URL.
//   release-guard --version <x.y.z> [--root <src/generated>] [--foundry <foundry.toml>]
//       Fail-closed publish guard for rainix-tag-release's push-free deploy flow:
//       refuse to publish a tag whose commit did not actually cut this release's
//       snapshot. Verifies foundry.toml's [package].version equals the tag
//       version; that <root>/<version>/ (dots→underscores) exists in the tagged
//       commit and no LATER release is already frozen beside it; and — after the
//       caller re-runs the repo's NON-freezing generator on the tree — that
//       `git status` is empty AND <root>/<version>/ is byte-identical to the
//       freshly regenerated <root>/candidate/. A freeze copies the rolling
//       snapshot verbatim, so an equal record is exactly what freezing now would
//       write: stale, hand-edited and never-cut all fail. The frozen dir is never
//       removed — a deploy repo's generated released-suites lib imports it, so
//       removing it makes the tree uncompilable (rainlanguage/rainix#341). Runs
//       where git is on PATH.
//   subgraph-probe --host <ormi|goldsky> --base <query base> --name <name> --version <version>
//       subgraph-deploy's skip decision: is <name>/<version> already live on
//       its host? Exit 0 = deployed, 10 = confirmed missing, 1 = anything else
//       (transport/HTTP failure after retries, unrecognised body, wrong Ormi
//       query base, malformed argument) — so a failed probe can never read as
//       "not deployed" and trigger a deploy. Needs no secret. Semantics:
//       subgraph_probe.rs module doc. Runs where curl is on PATH.
//   subgraph-build-hash <build dir>
//       subgraph-deploy's version label suffix: the first 16 hex digits of a
//       SHA-256 over every file in one network's `graph build` output, so an
//       unchanged build keeps its label and is skipped. Semantics:
//       subgraph_build_hash.rs module doc.
//   subgraph-targets <subgraph dir>
//       subgraph-build/test/deploy's targets: one `network TAB host TAB label-prefix
//       TAB manifest` line per network, from `<dir>/networks.json` or
//       `<dir>/manifests/<network>.yaml`; refuses a dir that is not a path of
//       plain names. Semantics: subgraph_targets.rs module doc.
//   verify-status-recheck --log <file> --config <file>
//       rainix-manual-sol-artifacts' second opinion on a `forge script
//       --verify` failure: when every failure in forge's log is a status
//       poll it could not read (0G chainscan answers forge's POST poll
//       without its guid), GET each GUID's status from the chain's
//       `[etherscan]` url in `forge config --json` and exit 0 only if all
//       read verified. Any other failure stands. Semantics:
//       verify_status_recheck.rs module doc.
//   safe-queue <rpc-url|alias> <safe> <out>
//   safe-queue --script <path/to/X.s.sol> --rpc-url <alias|url> --out <file>
//       A Safe's queued transactions from the Safe Queue Service, written to
//       <out> as parallel arrays (to, value, data, operation, nonce,
//       safeTxHash). `--script` reads the Safe from the script's
//       `queueSafe()` (opted into from its compiled ABI; none writes nothing
//       and exits 0; run after `forge build`). A queue that spans pages, has
//       two proposals at one nonce or a gap, sets gas/refund fields, or
//       disagrees with the chain's Safe Transaction Service is fatal. Needs
//       cast and curl (and forge for --script) on PATH. Semantics:
//       safe_queue.rs module doc.

mod agent_context_cap;
mod ci_gate;
mod codegen_declaration;
mod comment_loc_cap;
mod context_bytes;
mod env_ignored;
mod frozen_snapshots;
mod install_staged_config;
mod mutation_ledger;
mod no_cross_repo_candidates;
mod no_script_candidates;
mod no_submodules;
mod no_version_alias_remappings;
mod prompt_cap;
mod relative_src_imports;
mod release_guard;
mod rpc_preflight;
mod safe_queue;
mod soldeer_gate;
mod subgraph_build_hash;
mod subgraph_probe;
mod subgraph_targets;
mod verify_status_recheck;

use std::path::Path;

/// Print a GitHub Actions error annotation and exit nonzero. Shared by every
/// subcommand, so it lives at the crate root (`crate::fail`).
pub(crate) fn fail(msg: &str) -> ! {
    eprintln!("::error::{msg}");
    std::process::exit(1);
}

/// Value following `--name` (or `--name=value`) in the argument list.
fn flag(args: &[String], name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&prefix) {
            return Some(v.to_string());
        }
    }
    None
}

/// Every value following a repeated `--name`, in order.
fn flags(args: &[String], name: &str) -> Vec<String> {
    let prefix = format!("{name}=");
    let mut values = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            if let Some(v) = it.next() {
                values.push(v.clone());
            }
        } else if let Some(v) = a.strip_prefix(&prefix) {
            values.push(v.to_string());
        }
    }
    values
}

/// Numeric value following `--name`, or `default` when absent. A present but
/// unparseable value is a typo, not a request for the default — fail loud.
fn num(args: &[String], name: &str, default: u32) -> u32 {
    match flag(args, name) {
        None => default,
        Some(v) => v
            .parse()
            .unwrap_or_else(|_| fail(&format!("{name}: {v:?} is not a positive integer"))),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sub = args.get(1).map(String::as_str).unwrap_or("");
    match sub {
        "env-ignored" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            let offenders =
                env_ignored::check(dir).unwrap_or_else(|e| fail(&format!("env-ignored: {e}")));
            if offenders.is_empty() {
                println!("env-ignored: clean");
            } else {
                for line in offenders {
                    println!("{line}");
                }
                std::process::exit(1);
            }
        }
        "no-submodules" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            let offenders = no_submodules::check(dir);
            if offenders.is_empty() {
                println!("no-submodules: clean");
            } else {
                for line in offenders {
                    println!("{line}");
                }
                std::process::exit(1);
            }
        }
        "no-script-candidates" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("out/build-info"));
            match no_script_candidates::check(dir) {
                Err(e) => fail(&format!("no-script-candidates: {e}")),
                Ok(offenders) if offenders.is_empty() => println!("no-script-candidates: clean"),
                Ok(offenders) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "no-cross-repo-candidates" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            match no_cross_repo_candidates::check(dir) {
                Err(e) => fail(&format!("no-cross-repo-candidates: {e}")),
                Ok(offenders) if offenders.is_empty() => {
                    println!("no-cross-repo-candidates: clean")
                }
                Ok(offenders) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "no-version-alias-remappings" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            match no_version_alias_remappings::check(dir) {
                Err(e) => fail(&format!("no-version-alias-remappings: {e}")),
                Ok(offenders) if offenders.is_empty() => {
                    println!("no-version-alias-remappings: clean")
                }
                Ok(offenders) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "relative-src-imports" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            match relative_src_imports::check(dir) {
                Err(e) => fail(&format!("relative-src-imports: {e}")),
                Ok(offenders) if offenders.is_empty() => println!("relative-src-imports: clean"),
                Ok(offenders) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "agent-context-cap" => {
            let dir = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
            let (total, offenders) = agent_context_cap::check(dir);
            if offenders.is_empty() {
                println!(
                    "agent-context-cap: clean — {total} bytes loaded at session start (cap {})",
                    agent_context_cap::CAP_BYTES
                );
            } else {
                for line in offenders {
                    println!("{line}");
                }
                std::process::exit(1);
            }
        }
        "prompt-cap" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            let patterns = prompt_cap::parse_patterns(
                &flag(&args, "--paths")
                    .unwrap_or_else(|| fail("prompt-cap: --paths <globs> required, one per line")),
            );
            let cap =
                flag(&args, "--cap").unwrap_or_else(|| fail("prompt-cap: --cap <bytes> required"));
            let cap: u64 = cap.parse().unwrap_or_else(|_| {
                fail(&format!("prompt-cap: --cap {cap:?} is not a byte count"))
            });
            match prompt_cap::check(Path::new(&root), &patterns, cap) {
                Err(e) => fail(&format!("prompt-cap: {e}")),
                Ok((total, offenders)) if offenders.is_empty() => {
                    println!("prompt-cap: clean — {total} bytes of prompt (cap {cap})")
                }
                Ok((_, offenders)) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "comment-loc-cap" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            // Each bucket is capped on its own. One aggregate over the repo
            // lets a code-heavy test tree pay for prose in src, which is the
            // one place the ratio is worth reading.
            //
            // A bucket the CALLER named must select files: it named them, so
            // nothing there is a typo. The defaults are a guess that has to
            // hold for every repo, and not every repo has a `test/`, so an
            // empty default bucket is skipped — unless none counted anything,
            // which `report_buckets` rejects.
            let named = flags(&args, "--bucket");
            let (specs, caller_named) = if !named.is_empty() {
                (named, true)
            } else if let Some(paths) = flag(&args, "--paths") {
                (vec![paths], true)
            } else {
                (
                    comment_loc_cap::DEFAULT_BUCKETS
                        .iter()
                        .map(|b| b.to_string())
                        .collect(),
                    false,
                )
            };
            let mut buckets = Vec::new();
            for spec in specs {
                let paths = comment_loc_cap::parse_paths(&spec);
                if paths.is_empty() {
                    fail("comment-loc-cap: a bucket names no directory");
                }
                match comment_loc_cap::scan(Path::new(&root), &paths) {
                    Err(comment_loc_cap::ScanError::NoSourceFile(_)) if !caller_named => {
                        buckets.push((spec, Vec::new()))
                    }
                    Err(e) => fail(&format!("comment-loc-cap: {e}")),
                    Ok(files) => buckets.push((spec, files)),
                }
            }
            match comment_loc_cap::report_buckets(&buckets) {
                Err(e) => fail(&format!("comment-loc-cap: {e}")),
                Ok((lines, over)) => {
                    for line in lines {
                        println!("{line}");
                    }
                    if over {
                        std::process::exit(1);
                    }
                }
            }
        }
        "mutation-ledger" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            let path =
                flag(&args, "--path").unwrap_or_else(|| mutation_ledger::LEDGER_PATH.to_string());
            mutation_ledger::run(Path::new(&root), &path);
        }
        "ci-gate" => {
            let timeout = num(&args, "--timeout-secs", 7200);
            let poll = num(&args, "--poll-secs", 30);
            let grace = num(&args, "--grace-secs", 120);
            ci_gate::run(u64::from(timeout), u64::from(poll), u64::from(grace));
        }
        "soldeer-gate" => {
            let pkg = flag(&args, "--package")
                .unwrap_or_else(|| fail("soldeer-gate: --package <name> required"));
            soldeer_gate::run(&pkg, flag(&args, "--github-output").as_deref());
        }
        "codegen-declaration" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            let state = flag(&args, "--state")
                .unwrap_or_else(|| fail("codegen-declaration: --state <file> required"));
            match args.get(2).map(String::as_str).unwrap_or("") {
                "mark" => codegen_declaration::run_mark(Path::new(&root), Path::new(&state)),
                "verify" => {
                    let log = flag(&args, "--log").unwrap_or_else(|| {
                        fail("codegen-declaration verify: --log <file> required")
                    });
                    codegen_declaration::run_verify(
                        Path::new(&root),
                        Path::new(&state),
                        Path::new(&log),
                    );
                }
                other => fail(&format!(
                    "codegen-declaration: phase must be `mark` or `verify`, got {other:?}"
                )),
            }
        }
        "install-staged-config" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            install_staged_config::run(Path::new(&root));
        }
        "snapshots-append-only" => {
            let base = flag(&args, "--base").unwrap_or_else(|| "origin/main".to_string());
            let root = flag(&args, "--root").unwrap_or_else(|| "src/generated".to_string());
            match frozen_snapshots::check(Path::new("."), &base, &root) {
                Err(e) => fail(&e),
                Ok(offenders) if offenders.is_empty() => println!("snapshots-append-only: clean"),
                Ok(offenders) => {
                    for line in offenders {
                        println!("{line}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "release-guard" => {
            let version = flag(&args, "--version")
                .unwrap_or_else(|| fail("release-guard: --version <x.y.z> required"));
            let root = flag(&args, "--root").unwrap_or_else(|| "src/generated".to_string());
            let foundry = flag(&args, "--foundry").unwrap_or_else(|| "foundry.toml".to_string());
            release_guard::run(&version, &root, &foundry);
        }
        "subgraph-probe" => {
            let host = flag(&args, "--host")
                .unwrap_or_else(|| fail("subgraph-probe: --host <ormi|goldsky> required"));
            let host = subgraph_probe::Host::parse(&host)
                .unwrap_or_else(|e| fail(&format!("subgraph-probe: {e}")));
            let base = flag(&args, "--base")
                .unwrap_or_else(|| fail("subgraph-probe: --base <query base url> required"));
            let name =
                flag(&args, "--name").unwrap_or_else(|| fail("subgraph-probe: --name required"));
            let version = flag(&args, "--version")
                .unwrap_or_else(|| fail("subgraph-probe: --version required"));
            subgraph_probe::run(host, &base, &name, &version);
        }
        "subgraph-build-hash" => {
            let dir = args
                .get(2)
                .unwrap_or_else(|| fail("subgraph-build-hash: <build dir> required"));
            subgraph_build_hash::run(dir);
        }
        "subgraph-targets" => {
            let dir = args
                .get(2)
                .unwrap_or_else(|| fail("subgraph-targets: <subgraph dir> required"));
            subgraph_targets::run(dir);
        }
        "verify-status-recheck" => {
            let log = flag(&args, "--log")
                .unwrap_or_else(|| fail("verify-status-recheck: --log <file> required"));
            let config = flag(&args, "--config")
                .unwrap_or_else(|| fail("verify-status-recheck: --config <file> required"));
            verify_status_recheck::run(Path::new(&log), Path::new(&config));
        }
        "safe-queue" if args.get(2).is_some_and(|a| !a.starts_with("--")) => {
            let [_, _, rpc, safe, out] = args.as_slice() else {
                fail("safe-queue: <rpc-url|alias> <safe> <out> required");
            };
            safe_queue::run_safe(rpc, safe, Path::new(out));
        }
        "safe-queue" => {
            let script = flag(&args, "--script")
                .unwrap_or_else(|| fail("safe-queue: --script <path/to/X.s.sol> required"));
            let rpc = flag(&args, "--rpc-url")
                .unwrap_or_else(|| fail("safe-queue: --rpc-url <alias|url> required"));
            let out =
                flag(&args, "--out").unwrap_or_else(|| fail("safe-queue: --out <file> required"));
            safe_queue::run(&script, &rpc, Path::new(&out));
        }
        "rpc-preflight" => {
            let root = flag(&args, "--root").unwrap_or_else(|| ".".to_string());
            // There is no stdout fallback on purpose: the selected URL may be
            // secret-derived, so the only sink it may reach is a file. Without
            // one, fail rather than print.
            let github_env = flag(&args, "--github-env")
                .or_else(|| std::env::var("GITHUB_ENV").ok())
                .unwrap_or_else(|| {
                    fail("rpc-preflight: --github-env <file> required (or set GITHUB_ENV)")
                });
            let samples = num(&args, "--samples", 3);
            let timeout = num(&args, "--timeout", 15);
            // Simultaneous requests per load round, used to test for plan
            // throttling. The sequential checks are paced by their own round
            // trips, which is a request rate no throttle reacts to, so without
            // a burst an endpoint that is merely rate-limited looks perfectly
            // healthy. `--samples` rounds of this size are run back to back,
            // because the first burst after an idle period comes out of a full
            // token bucket and passes even on an endpoint that then collapses.
            // 16 is the smallest size that separated the throttled endpoints
            // from the healthy ones when the table was measured; 0 disables the
            // load check entirely.
            let burst = num(&args, "--burst", 16);
            // Deploy/broadcast paths only ever read head state; requiring
            // archive there would reject a healthy pruning endpoint.
            let archive = !args.iter().any(|a| a == "--no-archive");
            // --proxy-config <file>: write an eRPC config with per-request
            // failover instead of selecting one URL (see run_proxy).
            if let Some(config) = flag(&args, "--proxy-config") {
                let port = num(&args, "--proxy-port", 4000);
                let port =
                    u16::try_from(port).unwrap_or_else(|_| fail("--proxy-port: must fit in a u16"));
                rpc_preflight::run_proxy(
                    Path::new(&root),
                    Path::new(&github_env),
                    Path::new(&config),
                    timeout,
                    archive,
                    port,
                );
                return;
            }
            rpc_preflight::run(
                Path::new(&root),
                Path::new(&github_env),
                samples,
                timeout,
                archive,
                burst,
            );
        }
        other => {
            eprintln!(
                "rainix-static: unknown subcommand {other:?} \
                 (available: no-submodules, no-script-candidates, no-cross-repo-candidates, relative-src-imports, agent-context-cap, prompt-cap, \
                 comment-loc-cap, codegen-declaration, install-staged-config, snapshots-append-only, \
                 mutation-ledger, ci-gate, soldeer-gate, rpc-preflight, release-guard, \
                 subgraph-probe, subgraph-build-hash, subgraph-targets, verify-status-recheck, \
                 safe-queue)"
            );
            std::process::exit(2);
        }
    }
}
