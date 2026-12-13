//! Read-only calls to the node's own local API. Loopback only, a short allowlist of methods,
//! small timeouts. Nothing here can sign, submit or change anything.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BODY: usize = 1 << 20;
const JSON_RPC_ALLOWED: [&str; 3] = ["eth_syncing", "net_peerCount", "eth_blockNumber"];
const BEACON_ALLOWED: [&str; 2] = ["/eth/v1/node/syncing", "/eth/v1/node/peer_count"];

fn http(port: u16, request: &str) -> Result<String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, TIMEOUT).context("connect to local API")?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(request.as_bytes())?;
    let mut raw = Vec::new();
    stream
        .take(MAX_BODY as u64)
        .read_to_end(&mut raw)
        .context("read local API reply")?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .context("malformed HTTP reply")?;
    ensure!(
        head.starts_with("HTTP/1.") && head.contains(" 200"),
        "local API did not answer 200"
    );
    Ok(body.to_owned())
}

/// JSON-RPC over HTTP to the execution client.
pub fn json_rpc(port: u16, method: &str) -> Result<Value> {
    ensure!(
        JSON_RPC_ALLOWED.contains(&method),
        "method {method} is not allowed"
    );
    let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":[]}).to_string();
    let request = format!(
        "POST / HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let value: Value = serde_json::from_str(&http(port, &request)?)?;
    if let Some(error) = value.get("error") {
        bail!("RPC error: {error}");
    }
    value
        .get("result")
        .cloned()
        .context("RPC reply has no result")
}

/// GET against the consensus client's beacon API.
pub fn beacon_get(port: u16, path: &str) -> Result<Value> {
    ensure!(BEACON_ALLOWED.contains(&path), "path {path} is not allowed");
    let request =
        format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nAccept: application/json\r\n\r\n");
    Ok(serde_json::from_str(&http(port, &request)?)?)
}

pub fn parse_hex(value: &Value) -> Option<u64> {
    u64::from_str_radix(value.as_str()?.trim_start_matches("0x"), 16).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionState {
    pub syncing: bool,
    pub current_block: Option<u64>,
    pub highest_block: Option<u64>,
    pub peers: Option<u64>,
}

impl ExecutionState {
    /// Blocks behind the highest block the node knows about. `None` if not syncing or unknown.
    pub fn lag_blocks(&self) -> Option<u64> {
        self.highest_block
            .zip(self.current_block)
            .map(|(h, c)| h.saturating_sub(c))
    }
}

pub fn execution_state(port: u16) -> Result<ExecutionState> {
    let sync = json_rpc(port, "eth_syncing")?;
    let (syncing, current, highest) = match &sync {
        Value::Bool(false) => (false, None, None),
        Value::Object(o) => (
            true,
            o.get("currentBlock").and_then(parse_hex),
            o.get("highestBlock").and_then(parse_hex),
        ),
        _ => bail!("unexpected eth_syncing reply"),
    };
    let current = current.or_else(|| {
        json_rpc(port, "eth_blockNumber")
            .ok()
            .as_ref()
            .and_then(parse_hex)
    });
    let peers = json_rpc(port, "net_peerCount")
        .ok()
        .as_ref()
        .and_then(parse_hex);
    Ok(ExecutionState {
        syncing,
        current_block: current,
        highest_block: highest,
        peers,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsensusState {
    pub syncing: bool,
    pub sync_distance: Option<u64>,
    pub head_slot: Option<u64>,
    pub peers: Option<u64>,
}

fn number(value: &Value) -> Option<u64> {
    match value {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

pub fn consensus_state(port: u16) -> Result<ConsensusState> {
    let sync = beacon_get(port, "/eth/v1/node/syncing")?;
    let data = sync.get("data").context("beacon reply has no data")?;
    let peers = beacon_get(port, "/eth/v1/node/peer_count")
        .ok()
        .and_then(|v| {
            v.get("data")
                .and_then(|d| d.get("connected"))
                .and_then(number)
        });
    Ok(ConsensusState {
        syncing: data
            .get("is_syncing")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        sync_distance: data.get("sync_distance").and_then(number),
        head_slot: data.get("head_slot").and_then(number),
        peers,
    })
}

/// Round-trip times in microseconds for `calls` cheap read-only requests.
pub fn latency_series(port: u16, calls: usize) -> Result<Vec<f64>> {
    let mut out = Vec::with_capacity(calls);
    for _ in 0..calls {
        let start = Instant::now();
        json_rpc(port, "eth_blockNumber")?;
        out.push(start.elapsed().as_secs_f64() * 1e6);
    }
    Ok(out)
}

/// Nearest-rank percentile of already collected values.
pub fn percentile(values: &[f64], pct: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((pct / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::BufRead, net::TcpListener, thread};

    fn serve(reply: fn(&str) -> String) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut head = String::new();
                let mut len = 0usize;
                loop {
                    head.clear();
                    reader.read_line(&mut head).unwrap();
                    if head.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = head.to_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let payload = reply(&format!("{first}{body}"));
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{payload}"
                );
            }
        });
        port
    }

    fn execution_reply(request: &str) -> String {
        let result = if request.contains("eth_syncing") {
            r#"{"currentBlock":"0x64","highestBlock":"0x6e"}"#
        } else if request.contains("net_peerCount") {
            r#""0x19""#
        } else {
            r#""0x64""#
        };
        format!(r#"{{"jsonrpc":"2.0","id":1,"result":{result}}}"#)
    }

    #[test]
    fn reads_execution_sync_state_and_lag() {
        let port = serve(execution_reply);
        let state = execution_state(port).unwrap();
        assert!(state.syncing);
        assert_eq!(state.peers, Some(25));
        assert_eq!(state.lag_blocks(), Some(10));
    }

    #[test]
    fn synced_execution_node_reports_no_lag() {
        let port = serve(|r| {
            let result = if r.contains("eth_syncing") {
                "false"
            } else {
                r#""0x10""#
            };
            format!(r#"{{"jsonrpc":"2.0","id":1,"result":{result}}}"#)
        });
        let state = execution_state(port).unwrap();
        assert!(!state.syncing);
        assert_eq!(state.lag_blocks(), None);
        assert_eq!(state.current_block, Some(16));
    }

    #[test]
    fn reads_beacon_sync_distance_and_peers() {
        let port = serve(|r| {
            if r.contains("peer_count") {
                r#"{"data":{"connected":"42"}}"#.into()
            } else {
                r#"{"data":{"head_slot":"1000","sync_distance":"3","is_syncing":true}}"#.into()
            }
        });
        let state = consensus_state(port).unwrap();
        assert_eq!(state.sync_distance, Some(3));
        assert_eq!(state.peers, Some(42));
        assert!(state.syncing);
    }

    #[test]
    fn only_allowlisted_methods_are_sent() {
        assert!(json_rpc(1, "eth_sendRawTransaction").is_err());
        assert!(json_rpc(1, "personal_unlockAccount").is_err());
        assert!(beacon_get(1, "/eth/v1/validator/duties/attester/1").is_err());
    }

    #[test]
    fn closed_port_is_an_error_not_a_success() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        assert!(execution_state(port).is_err());
    }

    #[test]
    fn percentiles_use_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), Some(50.0));
        assert_eq!(percentile(&v, 95.0), Some(95.0));
        assert_eq!(percentile(&v, 99.0), Some(99.0));
        assert_eq!(percentile(&[], 99.0), None);
    }

    #[test]
    fn latency_series_measures_real_round_trips() {
        let port = serve(execution_reply);
        let values = latency_series(port, 5).unwrap();
        assert_eq!(values.len(), 5);
        assert!(values.iter().all(|v| *v > 0.0));
    }
}
