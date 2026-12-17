//! `safe-queue` — a Safe's queued (proposed, unexecuted) transactions, written
//! as parallel arrays (`to`, `value`, `data`, `operation`, `nonce`,
//! `safeTxHash`) for a script to replay on a fork before its entrypoint.
//!
//! `safe-queue <rpc> <safe> <out>` reads the given Safe. `safe-queue --script`
//! reads the Safe a script's `queueSafe() returns (address)` names, opted into
//! from its compiled ABI (run it after `forge build`); no `queueSafe()` writes
//! nothing.
//!
//! The queue is the Safe Queue Service's (`SAFE_API_URL`, default
//! https://api.safe.global/queue, sent `SAFE_API_KEY` when set), the service
//! the Safe web app reads and writes. It must be one proposal per nonce from
//! the Safe's on-chain nonce, without a gap, and no queued transaction may set
//! `safeTxGas`, `baseGas`, `gasPrice`, `gasToken` or `refundReceiver` (the
//! replay zeroes them). The chain's Safe Transaction Service (its URL from the
//! Safe config service, `SAFE_CONFIG_URL`, default
//! https://safe-config.safe.global) can hold proposals the Queue Service does
//! not: it must report the Safe's on-chain nonce and every proposal it lists
//! from that nonce must be in the queue. Any refusal writes nothing. Runs where
//! cast, curl (and for `--script`, forge) are on PATH.

use crate::{fail, soldeer_gate::split_status_body};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USER_AGENT: &str = "rainix-static";
const DEFAULT_QUEUE_API: &str = "https://api.safe.global/queue";
const DEFAULT_CONFIG_API: &str = "https://safe-config.safe.global";
const ZERO_ADDRESS: &str = "0x0000000000000000000000000000000000000000";
const QUEUE_SERVICE: &str = "the Safe Queue Service";

/// Whether a forge artifact's ABI has a function named `queueSafe`.
pub(crate) fn abi_has_queue_safe(artifact: &Value) -> bool {
    artifact
        .get("abi")
        .and_then(Value::as_array)
        .is_some_and(|abi| {
            abi.iter().any(|e| {
                e.get("type").and_then(Value::as_str) == Some("function")
                    && e.get("name").and_then(Value::as_str) == Some("queueSafe")
            })
        })
}

/// forge's artifact dir for a script: `<out>/<file name>`.
pub(crate) fn artifact_dir(out: &Path, script: &str) -> Result<PathBuf, String> {
    let name = Path::new(script)
        .file_name()
        .ok_or_else(|| format!("--script {script:?} has no file name"))?;
    Ok(out.join(name))
}

/// Whether any `*.json` artifact in `dir` has `queueSafe` in its ABI. A
/// missing dir or an unreadable artifact is an error.
pub(crate) fn script_has_queue_safe(dir: &Path) -> Result<bool, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut found = false;
    for entry in rd {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let at = |e: String| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(&path).map_err(|e| at(e.to_string()))?;
        let artifact: Value = serde_json::from_str(&text).map_err(|e| at(e.to_string()))?;
        found |= abi_has_queue_safe(&artifact);
    }
    Ok(found)
}

fn is_address(s: &str) -> bool {
    s.len() == 42 && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// The address returned by `forge script --sig 'queueSafe()' --json`, from the
/// output line carrying a non-null `returns`.
pub(crate) fn parse_forge_returns(stdout: &str) -> Result<String, String> {
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let Some(returns) = v.get("returns").filter(|r| !r.is_null()) else {
            continue;
        };
        let addr = returns
            .get("0")
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("queueSafe() returns has no address: {returns}"))?;
        if !is_address(addr) {
            return Err(format!("queueSafe() returned {addr:?}, not an address"));
        }
        return Ok(addr.to_string());
    }
    Err("forge output has no line carrying queueSafe()'s returns".to_string())
}

/// The leading decimal integer of a `cast` output (`5` or `5 [5e0]`).
pub(crate) fn parse_cast_uint(stdout: &str) -> Result<u64, String> {
    let tok = stdout
        .split_whitespace()
        .next()
        .ok_or_else(|| "cast printed nothing".to_string())?;
    tok.parse()
        .map_err(|_| format!("cast printed {tok:?}, not a u64"))
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

pub(crate) fn config_url(config_api: &str, chain_id: u64) -> String {
    format!(
        "{}/api/v1/chains/{chain_id}/",
        config_api.trim_end_matches('/')
    )
}

/// `.transactionService` of a Safe config chain response, without a trailing
/// slash.
pub(crate) fn transaction_service(config: &Value) -> Result<String, String> {
    let s = config
        .get("transactionService")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Safe config has no transactionService".to_string())?;
    Ok(s.trim_end_matches('/').to_string())
}

pub(crate) fn safe_url(service: &str, safe: &str) -> String {
    format!("{service}/api/v1/safes/{safe}/")
}

pub(crate) fn queue_url(service: &str, safe: &str, nonce: u64) -> String {
    format!(
        "{service}/api/v1/safes/{safe}/multisig-transactions/\
         ?executed=false&nonce__gte={nonce}&ordering=nonce&limit=100"
    )
}

pub(crate) fn queue_service_url(api: &str, safe: &str, chain_id: u64) -> String {
    format!(
        "{}/api/v1/multisig-transactions/queue?safes={safe}:{chain_id}&nonceOrder=asc&limit=100",
        api.trim_end_matches('/')
    )
}

fn nonce_of(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok()
        }
        _ => None,
    }
}

fn tx_nonce(tx: &Value) -> Result<u64, String> {
    nonce_of(tx.get("nonce"))
        .ok_or_else(|| format!("queued transaction has no integer nonce: {tx}"))
}

fn field(tx: &Value, key: &str) -> Result<Value, String> {
    tx.get(key)
        .filter(|v| !v.is_null())
        .cloned()
        .ok_or_else(|| format!("queued transaction has no {key}: {tx}"))
}

fn as_text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// Null, `0` or the zero address.
fn is_zero(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        _ => as_text(v).is_some_and(|s| {
            s == "0" || (s.len() == 42 && s.starts_with("0x") && s[2..].bytes().all(|b| b == b'0'))
        }),
    }
}

/// The results of a multisig-transactions response, refused unless they are
/// all of them in one page.
fn one_page(page: &Value) -> Result<&Vec<Value>, String> {
    let results = page
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("multisig-transactions response has no results: {page}"))?;
    if page.get("next").is_some_and(|n| !n.is_null())
        || page.get("count").and_then(Value::as_u64) != Some(results.len() as u64)
    {
        return Err("the queue does not fit in one page".to_string());
    }
    Ok(results)
}

/// Refuses a Transaction Service Safe response whose nonce is not the chain's.
pub(crate) fn check_service_nonce(info: &Value, nonce: u64) -> Result<(), String> {
    match nonce_of(info.get("nonce")) {
        Some(n) if n == nonce => Ok(()),
        _ => Err(format!(
            "the Safe Transaction Service reports nonce {}, the chain {nonce}: it has not caught up \
             with the Safe's executed transactions. Rerun once it has",
            info.get("nonce").unwrap_or(&Value::Null)
        )),
    }
}

/// The queue file for the Queue Service's response, refused unless it is the
/// whole queue of `safe` on `chain_id` (one proposal per nonce, from `nonce`
/// with no gap) and replays unchanged with the gas and refund fields at zero.
/// Null `data` is written as `"0x"`, null `to` as the zero address; other
/// values as the service gives them.
pub(crate) fn build_queue(
    page: &Value,
    nonce: u64,
    safe: &str,
    chain_id: u64,
) -> Result<Value, String> {
    let results = one_page(page)?;
    let mut seen = HashSet::new();
    let mut nonces = Vec::with_capacity(results.len());
    for tx in results {
        let n = tx_nonce(tx)?;
        if !seen.insert(n) {
            return Err(format!(
                "two proposals at nonce {n}. Its proposer deletes one, or the owners execute one, then rerun"
            ));
        }
        nonces.push(n);
    }
    for (i, n) in nonces.iter().enumerate() {
        let want = nonce + i as u64;
        if *n != want {
            return Err(format!(
                "the queue {nonces:?} is not one proposal per nonce from the Safe nonce {nonce}, \
                 without a gap: nonce {n} where {want} is next"
            ));
        }
    }
    for tx in results {
        let same_safe = tx
            .get("safe")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case(safe));
        if !same_safe || as_text(tx.get("chainId")) != Some(chain_id.to_string()) {
            return Err(format!(
                "the Queue Service answered for another Safe or chain: {tx}"
            ));
        }
        let gas = [
            "safeTxGas",
            "baseGas",
            "gasPrice",
            "gasToken",
            "refundReceiver",
        ];
        if gas.iter().any(|k| !is_zero(tx.get(*k))) {
            return Err(format!(
                "the queued transaction at nonce {} sets safeTxGas, baseGas, gasPrice, gasToken or \
                 refundReceiver; the queue is replayed with them at zero. Execute or delete it, then rerun",
                tx_nonce(tx)?
            ));
        }
    }
    let keys = ["to", "value", "data", "operation", "nonce", "safeTxHash"];
    let mut cols: Vec<(&str, Vec<Value>)> = keys
        .into_iter()
        .map(|k| (k, Vec::with_capacity(results.len())))
        .collect();
    for tx in results {
        for (k, col) in &mut cols {
            let default = match *k {
                "data" => Some("0x"),
                "to" => Some(ZERO_ADDRESS),
                _ => None,
            };
            let v = match (tx.get(*k).filter(|v| !v.is_null()), default) {
                (Some(v), _) => v.clone(),
                (None, Some(d)) => Value::String(d.to_string()),
                (None, None) => field(tx, k)?,
            };
            col.push(if *k == "nonce" {
                Value::from(tx_nonce(tx)?)
            } else {
                v
            });
        }
    }
    let mut out = Map::new();
    for (k, col) in cols {
        out.insert(k.to_string(), Value::Array(col));
    }
    Ok(Value::Object(out))
}

fn pairs(results: &[Value]) -> Result<Vec<String>, String> {
    results
        .iter()
        .map(|tx| {
            let hash = field(tx, "safeTxHash")?;
            let hash = hash
                .as_str()
                .ok_or_else(|| format!("queued transaction safeTxHash is not a string: {tx}"))?;
            Ok(format!("{}:{}", tx_nonce(tx)?, hash.to_ascii_lowercase()))
        })
        .collect()
}

/// `nonce:safeTxHash` of each proposal the Transaction Service lists that the
/// Queue Service's queue does not.
pub(crate) fn only_in_transaction_service(
    tx_page: &Value,
    queue_page: &Value,
) -> Result<Vec<String>, String> {
    let queue: HashSet<String> = pairs(one_page(queue_page)?)?.into_iter().collect();
    Ok(pairs(one_page(tx_page)?)?
        .into_iter()
        .filter(|p| !queue.contains(p))
        .collect())
}

fn run_tool(cmd: &str, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: failed to spawn: {e}"))?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input.as_bytes())
            .map_err(|e| format!("{cmd}: stdin: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{cmd} {}: {}\n{}\n{}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// GET `url` from `service` with curl and parse a 200 body as JSON. Not `-L`:
/// a redirect is a failure. `--proto =https` pins the scheme. The key goes
/// through stdin, never argv.
fn curl_json(service: &str, url: &str, key: Option<&str>) -> Result<Value, String> {
    let headers = key.map(|k| format!("Authorization: Bearer {k}\n"));
    let mut args = vec![
        "-sS",
        "--proto",
        "=https",
        "--connect-timeout",
        "15",
        "--max-time",
        "60",
        "-A",
        USER_AGENT,
        "-H",
        "Accept: application/json",
    ];
    if headers.is_some() {
        args.extend(["-H", "@-"]);
    }
    args.extend(["-w", "\n%{http_code}", url]);
    let stdout = run_tool("curl", &args, headers.as_deref())?;
    let (status, body) = split_status_body(&stdout)?;
    if status != 200 {
        let hint = match (status, service == QUEUE_SERVICE && key.is_none()) {
            (401 | 403 | 429, true) => format!(
                " Keyless read refused or rate-limited by {service}: rerun later, or set SAFE_API_KEY \
                 to a read-only Safe API key."
            ),
            (401 | 403 | 429, false) => {
                format!(" Read refused or rate-limited by {service}: rerun later.")
            }
            _ => String::new(),
        };
        return Err(format!("GET {url}: HTTP {status}: {}{hint}", body.trim()));
    }
    serde_json::from_str(&body).map_err(|e| format!("GET {url}: {e}"))
}

fn or_fail<T>(r: Result<T, String>) -> T {
    r.unwrap_or_else(|e| fail(&format!("safe-queue: {e}")))
}

/// `safe-queue --script`: the queue of the Safe the script's `queueSafe()`
/// names, or nothing when it has none.
pub(crate) fn run(script: &str, rpc: &str, out: &Path) -> ! {
    let dir = or_fail(artifact_dir(Path::new("out"), script));
    if !or_fail(script_has_queue_safe(&dir)) {
        println!("{script} has no queueSafe(); no Safe queue");
        std::process::exit(0);
    }
    let forge = or_fail(run_tool(
        "forge",
        &[
            "script",
            script,
            "--sig",
            "queueSafe()",
            "--rpc-url",
            rpc,
            "--json",
        ],
        None,
    ));
    let safe = or_fail(parse_forge_returns(&forge));
    run_safe(rpc, &safe, out)
}

/// `safe-queue <rpc> <safe> <out>`.
pub(crate) fn run_safe(rpc: &str, safe: &str, out: &Path) -> ! {
    if !is_address(safe) {
        fail(&format!("safe-queue: {safe:?} is not an address"));
    }
    let chain_id = or_fail(
        run_tool("cast", &["chain-id", "--rpc-url", rpc], None).and_then(|s| parse_cast_uint(&s)),
    );
    let nonce = or_fail(
        run_tool(
            "cast",
            &["call", safe, "nonce()(uint256)", "--rpc-url", rpc],
            None,
        )
        .and_then(|s| parse_cast_uint(&s)),
    );
    let at = |e: String| format!("Safe {safe} on chain {chain_id}: {e}");
    let key = std::env::var("SAFE_API_KEY").ok().filter(|k| !k.is_empty());
    let config_api = env_or("SAFE_CONFIG_URL", DEFAULT_CONFIG_API);
    let queue_api = env_or("SAFE_API_URL", DEFAULT_QUEUE_API);
    let config = or_fail(curl_json(
        "the Safe config service",
        &config_url(&config_api, chain_id),
        None,
    ));
    let service = or_fail(transaction_service(&config).map_err(at));
    let tx_service = "the Safe Transaction Service";
    let info = or_fail(curl_json(tx_service, &safe_url(&service, safe), None));
    or_fail(check_service_nonce(&info, nonce).map_err(at));
    let queue_page = or_fail(curl_json(
        QUEUE_SERVICE,
        &queue_service_url(&queue_api, safe, chain_id),
        key.as_deref(),
    ));
    let tx_page = or_fail(curl_json(
        tx_service,
        &queue_url(&service, safe, nonce),
        None,
    ));
    let queue = or_fail(build_queue(&queue_page, nonce, safe, chain_id).map_err(at));
    let only = or_fail(only_in_transaction_service(&tx_page, &queue_page).map_err(at));
    if !only.is_empty() {
        fail(&format!(
            "safe-queue: nothing written: the Safe Transaction Service lists proposals for Safe {safe} \
             on chain {chain_id} from nonce {nonce} that the Safe Queue Service, the queue the Safe web \
             app shows, does not (nonce:safeTxHash): {only:?}. Rerun in a minute: the services copy \
             each other's writes within seconds. If it stays, the proposal can still be executed: its \
             proposer deletes it from the Transaction Service, or the owners execute a transaction at \
             its nonce"
        ));
    }
    let text = or_fail(serde_json::to_string_pretty(&queue).map_err(|e| e.to_string())) + "\n";
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        or_fail(std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display())));
    }
    or_fail(std::fs::write(out, &text).map_err(|e| format!("{}: {e}", out.display())));
    println!("Safe {safe} on chain {chain_id} at nonce {nonce}; queued:");
    print!("{text}");
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    fn tmp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "rainix-static-safe-queue-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const SAFE: &str = "0x3840aeDaEc8e82f79d8F6a8F6ADCa271E13E0329";

    const CHAIN: u64 = 8453;

    fn tx(nonce: u64, data: Value) -> Value {
        json!({
            "safe": SAFE,
            "chainId": CHAIN.to_string(),
            "safeTxGas": "0",
            "baseGas": "0",
            "gasPrice": "0",
            "gasToken": ZERO_ADDRESS,
            "refundReceiver": ZERO_ADDRESS,
            "to": format!("0x{:040x}", nonce),
            "value": "0",
            "data": data,
            "operation": 1,
            "nonce": nonce,
            "safeTxHash": format!("0x{:064x}", nonce),
            "confirmations": [],
        })
    }

    fn page(results: Vec<Value>) -> Value {
        json!({ "count": results.len(), "next": null, "previous": null, "results": results })
    }

    #[test]
    fn only_a_queue_safe_function_opts_in() {
        let with = |entry: Value| json!({ "abi": [{"type": "function", "name": "run"}, entry] });
        assert!(abi_has_queue_safe(&with(
            json!({"type": "function", "name": "queueSafe"})
        )));
        assert!(!abi_has_queue_safe(&with(
            json!({"type": "event", "name": "queueSafe"})
        )));
        assert!(!abi_has_queue_safe(&with(
            json!({"type": "error", "name": "queueSafe"})
        )));
        assert!(!abi_has_queue_safe(&with(
            json!({"type": "function", "name": "queueSafeX"})
        )));
        assert!(!abi_has_queue_safe(&json!({ "bytecode": {} })));
    }

    #[test]
    fn artifacts_live_under_the_script_file_name() {
        assert_eq!(
            artifact_dir(Path::new("out"), "script/20261123-x.s.sol").unwrap(),
            Path::new("out").join("20261123-x.s.sol")
        );
        assert!(artifact_dir(Path::new("out"), "script/..").is_err());
    }

    #[test]
    fn any_artifact_in_the_dir_opts_the_script_in() {
        let d = tmp_dir();
        std::fs::write(d.join("Lib.json"), json!({"abi": []}).to_string()).unwrap();
        std::fs::write(d.join("notes.txt"), "not json").unwrap();
        assert!(!script_has_queue_safe(&d).unwrap());
        std::fs::write(
            d.join("Script.json"),
            json!({"abi": [{"type": "function", "name": "queueSafe"}]}).to_string(),
        )
        .unwrap();
        assert!(script_has_queue_safe(&d).unwrap());
    }

    #[test]
    fn a_missing_dir_or_bad_artifact_is_an_error() {
        let d = tmp_dir();
        assert!(script_has_queue_safe(&d.join("absent")).is_err());
        std::fs::write(d.join("Bad.json"), "{").unwrap();
        assert!(script_has_queue_safe(&d).is_err());
    }

    #[test]
    fn the_safe_comes_from_the_returns_line() {
        let out = format!(
            "Compiling 1 files\n{{\"logs\":[],\"returns\":null}}\n\
             {{\"logs\":[],\"returns\":{{\"0\":{{\"internal_type\":\"address\",\"value\":\"{SAFE}\"}}}}}}\n"
        );
        assert_eq!(parse_forge_returns(&out).unwrap(), SAFE);
    }

    #[test]
    fn forge_output_without_an_address_is_an_error() {
        assert!(parse_forge_returns("{\"returns\":null}\n").is_err());
        assert!(parse_forge_returns("{\"returns\":{\"0\":{\"value\":\"0x12\"}}}").is_err());
        assert!(parse_forge_returns("{\"returns\":{\"0\":{\"value\":true}}}").is_err());
        assert!(parse_forge_returns("").is_err());
    }

    #[test]
    fn cast_uints_parse_with_or_without_the_exponent_form() {
        assert_eq!(parse_cast_uint("12\n").unwrap(), 12);
        assert_eq!(parse_cast_uint("16661 [1.666e4]\n").unwrap(), 16661);
        assert!(parse_cast_uint("").is_err());
        assert!(parse_cast_uint("0x0c").is_err());
    }

    #[test]
    fn the_transaction_service_loses_its_trailing_slash() {
        let service = |v: Value| transaction_service(&json!({ "transactionService": v }));
        assert_eq!(
            service(json!("https://safe-transaction-mainnet.safe.global/")).unwrap(),
            "https://safe-transaction-mainnet.safe.global"
        );
        assert!(service(json!("")).is_err());
        assert!(service(Value::Null).is_err());
        assert_eq!(
            queue_url("https://s", SAFE, 12),
            format!(
                "https://s/api/v1/safes/{SAFE}/multisig-transactions/\
                 ?executed=false&nonce__gte=12&ordering=nonce&limit=100"
            )
        );
    }

    #[test]
    fn service_urls_are_built_from_their_bases() {
        assert_eq!(config_url("https://c/", 1), "https://c/api/v1/chains/1/");
        assert_eq!(
            safe_url("https://s", SAFE),
            format!("https://s/api/v1/safes/{SAFE}/")
        );
        assert_eq!(
            queue_service_url("https://api.safe.global/queue/", SAFE, 8453),
            format!(
                "https://api.safe.global/queue/api/v1/multisig-transactions/queue\
                 ?safes={SAFE}:8453&nonceOrder=asc&limit=100"
            )
        );
    }

    #[test]
    fn the_queue_is_written_as_parallel_arrays_in_nonce_order() {
        let mut second = tx(13, Value::Null);
        second["to"] = Value::Null;
        second["nonce"] = json!("13");
        let q = build_queue(
            &page(vec![tx(12, json!("0xabcd")), second]),
            12,
            SAFE,
            CHAIN,
        )
        .unwrap();
        assert_eq!(
            q,
            json!({
                "to": [format!("0x{:040x}", 12), ZERO_ADDRESS],
                "value": ["0", "0"],
                "data": ["0xabcd", "0x"],
                "operation": [1, 1],
                "nonce": [12, 13],
                "safeTxHash": [format!("0x{:064x}", 12), format!("0x{:064x}", 13)],
            })
        );
    }

    #[test]
    fn an_empty_queue_is_empty_arrays() {
        assert_eq!(
            build_queue(&page(vec![]), 6, SAFE, CHAIN).unwrap(),
            json!({"to": [], "value": [], "data": [], "operation": [], "nonce": [], "safeTxHash": []})
        );
    }

    #[test]
    fn a_queue_that_spans_pages_is_refused() {
        let mut more = page(vec![tx(12, Value::Null)]);
        more["next"] = json!("https://s/next");
        assert!(build_queue(&more, 12, SAFE, CHAIN).is_err());
        let mut short = page(vec![tx(12, Value::Null)]);
        short["count"] = json!(2);
        assert!(build_queue(&short, 12, SAFE, CHAIN).is_err());
        let mut uncounted = page(vec![tx(12, Value::Null)]);
        uncounted.as_object_mut().unwrap().remove("count");
        assert!(build_queue(&uncounted, 12, SAFE, CHAIN).is_err());
        assert!(build_queue(&json!({"count": 0, "next": null}), 12, SAFE, CHAIN).is_err());
    }

    #[test]
    fn two_proposals_at_one_nonce_are_refused() {
        let q = page(vec![tx(12, Value::Null), tx(12, Value::Null)]);
        assert!(build_queue(&q, 12, SAFE, CHAIN).is_err());
    }

    #[test]
    fn a_gap_or_a_first_nonce_off_the_safes_is_refused() {
        let gap = page(vec![tx(12, Value::Null), tx(14, Value::Null)]);
        assert!(build_queue(&gap, 12, SAFE, CHAIN).is_err());
        assert!(build_queue(&page(vec![tx(13, Value::Null)]), 12, SAFE, CHAIN).is_err());
        assert!(build_queue(&page(vec![tx(11, Value::Null)]), 12, SAFE, CHAIN).is_err());
    }

    #[test]
    fn a_queued_transaction_missing_a_field_is_refused() {
        for key in ["value", "operation", "nonce", "safeTxHash"] {
            let mut t = tx(12, Value::Null);
            t[key] = Value::Null;
            assert!(
                build_queue(&page(vec![t]), 12, SAFE, CHAIN).is_err(),
                "{key}"
            );
        }
        let mut t = tx(12, Value::Null);
        t["nonce"] = json!("12a");
        assert!(build_queue(&page(vec![t]), 12, SAFE, CHAIN).is_err());
    }

    #[test]
    fn an_answer_for_another_safe_or_chain_is_refused() {
        let lower = page(vec![tx(12, Value::Null)]);
        assert!(build_queue(&lower, 12, &SAFE.to_ascii_lowercase(), CHAIN).is_ok());
        let other = "0x0000000000000000000000000000000000000001";
        assert!(build_queue(&lower, 12, other, CHAIN).is_err());
        assert!(build_queue(&lower, 12, SAFE, CHAIN + 1).is_err());
        let mut numeric = tx(12, Value::Null);
        numeric["chainId"] = json!(CHAIN);
        assert!(build_queue(&page(vec![numeric]), 12, SAFE, CHAIN).is_ok());
        let mut missing = tx(12, Value::Null);
        missing["safe"] = Value::Null;
        assert!(build_queue(&page(vec![missing]), 12, SAFE, CHAIN).is_err());
    }

    #[test]
    fn a_queued_transaction_setting_gas_or_refund_is_refused() {
        for (key, set) in [
            ("safeTxGas", json!("1")),
            ("baseGas", json!(1)),
            ("gasPrice", json!("1")),
            (
                "gasToken",
                json!("0x0000000000000000000000000000000000000001"),
            ),
            (
                "refundReceiver",
                json!("0x0000000000000000000000000000000000000001"),
            ),
        ] {
            let mut t = tx(12, Value::Null);
            t[key] = set;
            assert!(
                build_queue(&page(vec![t]), 12, SAFE, CHAIN).is_err(),
                "{key}"
            );
        }
        let mut zeroes = tx(12, Value::Null);
        zeroes["safeTxGas"] = json!(0);
        zeroes["gasToken"] = Value::Null;
        zeroes["refundReceiver"] = json!(ZERO_ADDRESS);
        assert!(build_queue(&page(vec![zeroes]), 12, SAFE, CHAIN).is_ok());
    }

    #[test]
    fn a_transaction_service_behind_the_chain_is_refused() {
        assert!(check_service_nonce(&json!({"nonce": "12"}), 12).is_ok());
        assert!(check_service_nonce(&json!({"nonce": 12}), 12).is_ok());
        assert!(check_service_nonce(&json!({"nonce": "11"}), 12).is_err());
        assert!(check_service_nonce(&json!({"nonce": 13}), 12).is_err());
        assert!(check_service_nonce(&json!({}), 12).is_err());
    }

    #[test]
    fn a_proposal_only_the_transaction_service_lists_is_reported() {
        let queue = page(vec![tx(12, Value::Null), tx(13, Value::Null)]);
        let mut upper = tx(13, Value::Null);
        upper["safeTxHash"] = json!(format!("0x{:064X}", 0xabu64));
        let mut lower = tx(13, Value::Null);
        lower["safeTxHash"] = json!(format!("0x{:064x}", 0xabu64));
        let queue_ab = page(vec![tx(12, Value::Null), lower]);
        assert_eq!(
            only_in_transaction_service(&page(vec![tx(12, Value::Null)]), &queue).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            only_in_transaction_service(&page(vec![upper.clone()]), &queue_ab).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            only_in_transaction_service(&page(vec![upper]), &queue).unwrap(),
            vec![format!("13:0x{:064x}", 0xabu64)]
        );
        let mut more = page(vec![tx(12, Value::Null)]);
        more["next"] = json!("https://s/next");
        assert!(only_in_transaction_service(&more, &queue).is_err());
    }
}
