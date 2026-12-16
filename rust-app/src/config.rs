use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub node_id: u32,
    pub port: u16,
    pub peers: BTreeMap<u32, String>,
    pub peer_timeout: Duration,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let node_id: u32 = required(&get, "NODE_ID")?;
        if node_id == 0 {
            return Err(ConfigError("NODE_ID deve ser maior que zero".into()));
        }
        let port = optional(&get, "PORT", 8080)?;
        let timeout_ms = optional(&get, "PEER_TIMEOUT_MS", 2000)?;
        let peers = parse_peers(&get("PEERS").unwrap_or_default(), node_id)?;
        Ok(Self {
            node_id,
            port,
            peers,
            peer_timeout: Duration::from_millis(timeout_ms),
        })
    }
}

/// formato: "2=http://rust-2:8080,3=http://rust-3:8080"
pub fn parse_peers(raw: &str, self_id: u32) -> Result<BTreeMap<u32, String>, ConfigError> {
    let mut peers = BTreeMap::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (id, url) = item
            .split_once('=')
            .ok_or_else(|| ConfigError(format!("PEERS: '{item}' não está no formato id=url")))?;
        let id: u32 = id
            .trim()
            .parse()
            .map_err(|_| ConfigError(format!("PEERS: id inválido em '{item}'")))?;
        let url = url.trim().trim_end_matches('/');
        if !url.starts_with("http://") {
            return Err(ConfigError(format!(
                "PEERS: url deve começar com http:// em '{item}'"
            )));
        }
        if id == self_id {
            return Err(ConfigError(format!(
                "PEERS não deve conter o próprio nó ({id})"
            )));
        }
        if peers.insert(id, url.to_string()).is_some() {
            return Err(ConfigError(format!("PEERS: id {id} repetido")));
        }
    }
    Ok(peers)
}

fn required<T: std::str::FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Result<T, ConfigError> {
    let raw = get(key).ok_or_else(|| ConfigError(format!("{key} é obrigatório")))?;
    raw.trim()
        .parse()
        .map_err(|_| ConfigError(format!("{key} inválido: '{raw}'")))
}

fn optional<T: std::str::FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
    default: T,
) -> Result<T, ConfigError> {
    match get(key) {
        None => Ok(default),
        Some(raw) => raw
            .trim()
            .parse()
            .map_err(|_| ConfigError(format!("{key} inválido: '{raw}'"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn reads_full_config() {
        let c = Config::from_lookup(lookup(&[
            ("NODE_ID", "1"),
            ("PORT", "9000"),
            ("PEER_TIMEOUT_MS", "500"),
            ("PEERS", "2=http://rust-2:8080/, 3=http://rust-3:8080"),
        ]))
        .unwrap();
        assert_eq!(c.node_id, 1);
        assert_eq!(c.port, 9000);
        assert_eq!(c.peer_timeout, Duration::from_millis(500));
        assert_eq!(c.peers[&2], "http://rust-2:8080");
        assert_eq!(c.peers.len(), 2);
    }

    #[test]
    fn applies_defaults() {
        let c = Config::from_lookup(lookup(&[("NODE_ID", "3")])).unwrap();
        assert_eq!(c.port, 8080);
        assert!(c.peers.is_empty());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Config::from_lookup(lookup(&[])).is_err());
        assert!(Config::from_lookup(lookup(&[("NODE_ID", "0")])).is_err());
        assert!(Config::from_lookup(lookup(&[("NODE_ID", "x")])).is_err());
        assert!(parse_peers("2", 1).is_err());
        assert!(parse_peers("1=http://rust-1:8080", 1).is_err());
        assert!(parse_peers("2=rust-2:8080", 1).is_err());
        assert!(parse_peers("2=http://a,2=http://b", 1).is_err());
    }
}
