use std::collections::BTreeMap;
use std::time::Duration;

use crate::event::{Event, Message};

#[derive(Debug, Clone)]
pub struct Peers {
    urls: BTreeMap<u32, String>,
    http: reqwest::Client,
}

impl Peers {
    pub fn new(urls: BTreeMap<u32, String>, timeout: Duration) -> Self {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout)
            .build()
            .expect("cliente http sem tls sempre é construído");
        Self { urls, http }
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.urls.keys().copied()
    }

    pub fn contains(&self, id: u32) -> bool {
        self.urls.contains_key(&id)
    }

    pub async fn deliver(&self, to: u32, msg: &Message) -> Result<Event, String> {
        let url = self.url(to, "/interno/mensagem")?;
        let resp = self
            .http
            .post(url)
            .json(msg)
            .send()
            .await
            .map_err(describe)?;
        let resp = resp.error_for_status().map_err(describe)?;
        resp.json().await.map_err(describe)
    }

    pub async fn fetch_log(&self, id: u32) -> Result<Vec<Event>, String> {
        let url = self.url(id, "/registro")?;
        let resp = self.http.get(url).send().await.map_err(describe)?;
        let resp = resp.error_for_status().map_err(describe)?;
        resp.json().await.map_err(describe)
    }

    fn url(&self, id: u32, path: &str) -> Result<String, String> {
        self.urls
            .get(&id)
            .map(|base| format!("{base}{path}"))
            .ok_or_else(|| format!("nó {id} desconhecido"))
    }
}

fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "tempo esgotado".into()
    } else if e.is_connect() {
        "conexão recusada ou nó fora do ar".into()
    } else if let Some(status) = e.status() {
        format!("resposta {status}")
    } else {
        e.to_string()
    }
}
