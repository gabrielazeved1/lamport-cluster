use std::collections::BTreeMap;
use std::time::Duration;

use lamport_node::{Config, serve};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::net::TcpListener;

struct Cluster {
    urls: BTreeMap<u32, String>,
    http: reqwest::Client,
}

impl Cluster {
    /// sobe n nós no mesmo processo, cada um em sua porta, falando http de verdade.
    /// os ids em `down` recebem uma porta fechada, simulando um nó fora do ar.
    async fn start(n: u32, down: &[u32]) -> Self {
        let mut listeners = BTreeMap::new();
        let mut urls = BTreeMap::new();
        for id in 1..=n {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            urls.insert(id, format!("http://{}", l.local_addr().unwrap()));
            if !down.contains(&id) {
                listeners.insert(id, l);
            }
        }
        for (id, listener) in listeners {
            let config = Config {
                node_id: id,
                port: 0,
                peers: urls
                    .iter()
                    .filter(|(k, _)| **k != id)
                    .map(|(k, v)| (*k, v.clone()))
                    .collect(),
                peer_timeout: Duration::from_millis(500),
            };
            tokio::spawn(async move { serve(listener, &config, std::future::pending()).await });
        }
        Self {
            urls,
            http: reqwest::Client::new(),
        }
    }

    async fn get(&self, node: u32, path: &str) -> (StatusCode, Value) {
        let r = self
            .http
            .get(format!("{}{path}", self.urls[&node]))
            .send()
            .await
            .unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, node: u32, path: &str, body: Value) -> (StatusCode, Value) {
        let r = self
            .http
            .post(format!("{}{path}", self.urls[&node]))
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }

    async fn clock(&self, node: u32) -> u64 {
        self.get(node, "/estado").await.1["relogio"]
            .as_u64()
            .unwrap()
    }
}

#[tokio::test]
async fn health_and_status_follow_the_contract() {
    let c = Cluster::start(3, &[]).await;
    let r = c
        .http
        .get(format!("{}/health", c.urls[&1]))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    let (status, body) = c.get(2, "/estado").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["no"], 2);
    assert_eq!(body["relogio"], 0);
    assert_eq!(body["pares"], json!([1, 3]));
}

#[tokio::test]
async fn message_carries_the_clock_across_nodes() {
    let c = Cluster::start(3, &[]).await;

    let (status, local) = c.post(1, "/evento", json!({ "rotulo": "a" })).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(local["relogio"], 1);

    let (status, body) = c.post(1, "/enviar", json!({ "para": 2 })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["envio"]["relogio"], 2);
    assert_eq!(body["recebimento"]["relogio"], 3);
    assert_eq!(body["recebimento"]["origem"], body["envio"]["id"]);

    assert_eq!(c.clock(1).await, 2);
    assert_eq!(c.clock(2).await, 3);
    assert_eq!(c.clock(3).await, 0);
}

#[tokio::test]
async fn receiver_ahead_still_advances() {
    let c = Cluster::start(2, &[]).await;
    for _ in 0..5 {
        c.post(2, "/evento", json!({})).await;
    }
    let (_, body) = c.post(1, "/enviar", json!({ "para": 2 })).await;
    assert_eq!(body["envio"]["relogio"], 1);
    assert_eq!(body["recebimento"]["relogio"], 6);
}

#[tokio::test]
async fn event_without_body_is_accepted() {
    let c = Cluster::start(1, &[]).await;
    let r = c
        .http
        .post(format!("{}/evento", c.urls[&1]))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn rejects_invalid_requests() {
    let c = Cluster::start(2, &[]).await;
    assert_eq!(
        c.post(1, "/enviar", json!({ "para": 9 })).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        c.post(1, "/enviar", json!({ "para": 1 })).await.0,
        StatusCode::BAD_REQUEST
    );
    let long = "x".repeat(65);
    assert_eq!(
        c.post(1, "/evento", json!({ "rotulo": long })).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let forged = json!({ "de": 7, "incarnacao": 1, "evento": "n7-1", "relogio": 1000 });
    assert_eq!(
        c.post(1, "/interno/mensagem", forged).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(c.clock(1).await, 0);
}

#[tokio::test]
async fn send_to_a_dead_peer_is_still_a_local_event() {
    let c = Cluster::start(2, &[2]).await;
    let (status, body) = c.post(1, "/enviar", json!({ "para": 2 })).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["envio"]["relogio"], 1);
    assert!(body["erro"].as_str().unwrap().contains("nó 2"));
    assert_eq!(c.clock(1).await, 1);
}

#[tokio::test]
async fn timeline_merges_logs_and_flags_concurrency() {
    let c = Cluster::start(3, &[]).await;
    c.post(1, "/evento", json!({ "rotulo": "a" })).await;
    let (_, sent) = c.post(1, "/enviar", json!({ "para": 2 })).await;
    c.post(3, "/evento", json!({})).await;
    let (_, lone) = c.post(3, "/evento", json!({ "rotulo": "isolado" })).await;

    let (status, t) = c.get(3, "/linha-do-tempo").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(t["indisponiveis"], json!({}));

    let order: Vec<(u64, u64)> = t["eventos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["relogio"].as_u64().unwrap(), e["no"].as_u64().unwrap()))
        .collect();
    assert_eq!(order, [(1, 1), (1, 3), (2, 1), (2, 3), (3, 2)]);

    let recv_id = sent["recebimento"]["id"].as_str().unwrap();
    let lone_id = lone["id"].as_str().unwrap();
    let pairs = t["concorrentes"].as_array().unwrap();
    assert!(pairs.contains(&json!([lone_id, recv_id])));
    assert!(!pairs.contains(&json!([sent["envio"]["id"], recv_id])));
}

#[tokio::test]
async fn timeline_reports_unreachable_peers() {
    let c = Cluster::start(3, &[3]).await;
    c.post(1, "/evento", json!({})).await;
    let (status, t) = c.get(1, "/linha-do-tempo").await;
    assert_eq!(status, StatusCode::OK);
    assert!(t["indisponiveis"]["3"].is_string());
    assert_eq!(t["eventos"].as_array().unwrap().len(), 1);
}
