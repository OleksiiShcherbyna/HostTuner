//! Finds Ethereum execution, consensus and validator clients from `ps` text.
//! Only an allowlist of flags is kept. The rest of the command line is dropped on purpose,
//! because it can contain passwords and key paths.
use super::secrets::is_secret_path;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Execution,
    Consensus,
    Validator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkClass {
    Mainnet,
    Testnet,
    /// Not stated on the command line. Treated like mainnet for safety.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeClient {
    pub name: &'static str,
    pub layer: Layer,
    pub pid: u32,
    pub data_dir: Option<PathBuf>,
    pub api_port: Option<u16>,
    pub network: NetworkClass,
    pub network_name: Option<String>,
}

const TESTNETS: [&str; 6] = [
    "holesky", "sepolia", "hoodi", "goerli", "ephemery", "devnet",
];
const DATA_FLAGS: [&str; 4] = [
    "--datadir",
    "--data-dir",
    "--data-path",
    "--datadir.ancient",
];
const PORT_FLAGS: [&str; 8] = [
    "--http.port",
    "--http-port",
    "--rest-api-port",
    "--rest-port",
    "--rest.port",
    "--grpc-gateway-port",
    "--rpc-http-port",
    "--jsonrpc.port",
];

/// Default local API ports per client, tried only if the process listens on them.
pub fn default_api_ports(client: &NodeClient) -> &'static [u16] {
    match (client.layer, client.name) {
        (Layer::Execution, _) => &[8545],
        (_, "teku") => &[5051],
        (_, "prysm") => &[3500],
        (_, "lodestar") => &[9596],
        _ => &[5052],
    }
}

fn flag_value<'a>(tokens: &[&'a str], names: &[&str]) -> Option<&'a str> {
    for (i, t) in tokens.iter().enumerate() {
        for name in names {
            if let Some(v) = t.strip_prefix(&format!("{name}=")) {
                return Some(v);
            }
            if t == name {
                return tokens.get(i + 1).copied().filter(|v| !v.starts_with("--"));
            }
        }
    }
    None
}

fn classify_network(tokens: &[&str]) -> (NetworkClass, Option<String>) {
    let mut named =
        flag_value(tokens, &["--network", "--chain", "--networkid"]).map(str::to_lowercase);
    for t in tokens {
        let bare = t.trim_start_matches('-').to_lowercase();
        if t.starts_with("--") && (bare == "mainnet" || TESTNETS.contains(&bare.as_str())) {
            named = Some(bare);
        }
    }
    match named {
        Some(n) if n == "mainnet" || n == "1" => (NetworkClass::Mainnet, Some(n)),
        Some(n) if TESTNETS.iter().any(|t| n.contains(t)) => (NetworkClass::Testnet, Some(n)),
        Some(n) => (NetworkClass::Unknown, Some(n)),
        None => (NetworkClass::Unknown, None),
    }
}

fn identify(comm: &str, tokens: &[&str]) -> Option<(&'static str, Layer)> {
    let mut words: Vec<String> = vec![comm.to_lowercase()];
    for t in tokens.iter().take(8) {
        if !t.starts_with('-') {
            words.extend(t.rsplit('/').next().map(str::to_lowercase));
        }
    }
    let has = |n: &str| {
        words
            .iter()
            .any(|w| w == n || w.starts_with(&format!("{n}.")) || w.starts_with(&format!("{n}-")))
    };
    let any = |names: &[&str]| names.iter().any(|n| has(n));
    if has("geth") {
        return Some(("geth", Layer::Execution));
    }
    if any(&["nethermind", "nethermind.runner"])
        || words.iter().any(|w| w.starts_with("nethermind"))
    {
        return Some(("nethermind", Layer::Execution));
    }
    if has("besu") || tokens.iter().any(|t| t.contains("org.hyperledger.besu")) {
        return Some(("besu", Layer::Execution));
    }
    if has("erigon") {
        return Some(("erigon", Layer::Execution));
    }
    if has("reth") {
        return Some(("reth", Layer::Execution));
    }
    if has("lighthouse") {
        let after = tokens
            .iter()
            .position(|t| t.rsplit('/').next() == Some("lighthouse"))
            .map_or(0, |i| i + 1);
        let sub = tokens
            .iter()
            .skip(after)
            .find(|t| !t.starts_with('-'))
            .copied()
            .unwrap_or("");
        let layer = if matches!(sub, "vc" | "validator_client" | "validator-client") {
            Layer::Validator
        } else {
            Layer::Consensus
        };
        return Some(("lighthouse", layer));
    }
    if has("beacon-chain") || has("prysm") {
        return Some(("prysm", Layer::Consensus));
    }
    if words.first().map(String::as_str) == Some("validator") {
        return Some(("prysm", Layer::Validator));
    }
    if has("teku") || tokens.iter().any(|t| t.contains("tech.pegasys.teku")) {
        let validator = tokens.contains(&"validator-client");
        return Some((
            "teku",
            if validator {
                Layer::Validator
            } else {
                Layer::Consensus
            },
        ));
    }
    if any(&["nimbus_beacon_node", "nimbus-beacon-node"]) {
        return Some(("nimbus", Layer::Consensus));
    }
    if any(&["nimbus_validator_client"]) {
        return Some(("nimbus", Layer::Validator));
    }
    if has("lodestar") {
        let validator = tokens.contains(&"validator");
        return Some((
            "lodestar",
            if validator {
                Layer::Validator
            } else {
                Layer::Consensus
            },
        ));
    }
    None
}

/// Parses `ps -eo pid=,comm=,args=` output.
pub fn parse_ps(text: &str) -> Vec<NodeClient> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid: u32 = parts.next()?.parse().ok()?;
            let comm = parts.next()?;
            let tokens: Vec<&str> = parts.collect();
            let (name, layer) = identify(comm, &tokens)?;
            let data_dir = flag_value(&tokens, &DATA_FLAGS)
                .map(PathBuf::from)
                .filter(|p| !is_secret_path(p));
            let api_port = flag_value(&tokens, &PORT_FLAGS).and_then(|v| v.parse().ok());
            let (network, network_name) = classify_network(&tokens);
            Some(NodeClient {
                name,
                layer,
                pid,
                data_dir,
                api_port,
                network,
                network_name,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = "\
    1 systemd         /sbin/init splash
 1201 geth            /usr/local/bin/geth --sepolia --datadir /data/geth --http --http.port 8546 --authrpc.jwtsecret /secrets/jwt.hex
 1202 lighthouse      lighthouse bn --network sepolia --datadir=/data/lh --http --http-port 5053 --execution-jwt /secrets/jwt.hex
 1203 lighthouse      lighthouse vc --network sepolia --validators-dir /data/lh/validators --password=hunter2
 1300 nginx           nginx: worker process
 1400 beacon-chain    /usr/bin/beacon-chain --mainnet --datadir /data/prysm --wallet-password-file /root/pw.txt
 1401 validator       /usr/bin/validator --mainnet --wallet-dir /root/wallet
 1500 java            /usr/bin/java -cp teku/lib/* tech.pegasys.teku.Teku --network=holesky --data-path=/data/teku --rest-api-port=5051
";

    #[test]
    fn finds_clients_layers_and_networks() {
        let found = parse_ps(PS);
        let by = |pid| found.iter().find(|c| c.pid == pid).unwrap();
        assert_eq!(found.len(), 6);
        assert_eq!((by(1201).name, by(1201).layer), ("geth", Layer::Execution));
        assert_eq!(by(1201).network, NetworkClass::Testnet);
        assert_eq!(by(1201).api_port, Some(8546));
        assert_eq!(
            by(1201).data_dir.as_deref(),
            Some(std::path::Path::new("/data/geth"))
        );
        assert_eq!(by(1202).layer, Layer::Consensus);
        assert_eq!(by(1202).api_port, Some(5053));
        assert_eq!(by(1203).layer, Layer::Validator);
        assert_eq!(by(1400).network, NetworkClass::Mainnet);
        assert_eq!(by(1401).layer, Layer::Validator);
        assert_eq!((by(1500).name, by(1500).layer), ("teku", Layer::Consensus));
        assert_eq!(by(1500).network_name.as_deref(), Some("holesky"));
    }

    #[test]
    fn unknown_network_is_not_assumed_to_be_a_testnet() {
        let found = parse_ps(" 7 geth /usr/bin/geth --datadir /data/geth\n");
        assert_eq!(found[0].network, NetworkClass::Unknown);
    }

    #[test]
    fn secrets_never_survive_parsing() {
        let found = parse_ps(PS);
        let dump = format!("{found:?}");
        for needle in [
            "hunter2",
            "jwt",
            "wallet",
            "validators",
            "pw.txt",
            "password",
        ] {
            assert!(!dump.contains(needle), "{needle} leaked: {dump}");
        }
    }

    #[test]
    fn secret_looking_data_dir_is_dropped() {
        let found = parse_ps(" 9 geth geth --datadir /root/keystore-backup\n");
        assert!(found[0].data_dir.is_none());
    }

    #[test]
    fn other_processes_are_ignored() {
        assert!(parse_ps(" 5 postgres postgres: checkpointer\n 6 sshd sshd -D\n").is_empty());
    }
}
