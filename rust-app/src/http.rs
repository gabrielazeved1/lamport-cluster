use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Json, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::task::JoinSet;
use tracing::{info, warn};

use crate::config::Config;
use crate::event::{Event, Message};
use crate::node::Node;
use crate::peers::Peers;
use crate::timeline::{self, Timeline};

const MAX_LABEL_LEN: usize = 64;

#[derive(Clone)]
pub struct AppState {
    // std::sync::Mutex basta: nenhuma seção crítica atravessa um .await
    node: Arc<Mutex<Node>>,
    peers: Peers,
}

impl AppState {
    pub fn new(config: &Config) -> Self {
        Self {
            node: Arc::new(Mutex::new(Node::new(config.node_id, now_ms()))),
            peers: Peers::new(config.peers.clone(), config.peer_timeout),
        }
    }

    fn node(&self) -> MutexGuard<'_, Node> {
        // nenhuma operação do nó deixa o estado pela metade, então o veneno pode ser ignorado
        self.node.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/estado", get(status))
        .route("/registro", get(log))
        .route("/linha-do-tempo", get(timeline))
        .route("/evento", post(local_event))
        .route("/enviar", post(send))
        .route("/interno/mensagem", post(receive))
        .with_state(state)
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: serde_json::Value,
}

impl ApiError {
    fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        Self {
            status,
            body: json!({ "erro": msg.into() }),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Default, Deserialize)]
pub struct EventRequest {
    rotulo: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SendRequest {
    para: u32,
    rotulo: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    no: u32,
    relogio: u64,
    incarnacao: u64,
    eventos: usize,
    descartados: u64,
    pares: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct SendResponse {
    envio: Event,
    recebimento: Event,
}

#[derive(Debug, Serialize)]
pub struct TimelineResponse {
    #[serde(flatten)]
    linha: Timeline,
    indisponiveis: BTreeMap<u32, String>,
}

async fn health() -> &'static str {
    "ok\n"
}

async fn status(State(st): State<AppState>) -> Json<Status> {
    let node = st.node();
    Json(Status {
        no: node.id(),
        relogio: node.clock(),
        incarnacao: node.incarnation(),
        eventos: node.log().len(),
        descartados: node.dropped(),
        pares: st.peers.ids().collect(),
    })
}

async fn log(State(st): State<AppState>) -> Json<Vec<Event>> {
    Json(st.node().log().cloned().collect())
}

async fn local_event(
    State(st): State<AppState>,
    body: Option<Json<EventRequest>>,
) -> ApiResult<(StatusCode, Json<Event>)> {
    let label = validate_label(body.and_then(|Json(b)| b.rotulo))?;
    let event = st.node().local_event(label, now_ms());
    info!(no = event.no, relogio = event.relogio, id = %event.id, "evento local");
    Ok((StatusCode::CREATED, Json(event)))
}

async fn send(
    State(st): State<AppState>,
    Json(req): Json<SendRequest>,
) -> ApiResult<Json<SendResponse>> {
    if !st.peers.contains(req.para) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("nó {} não é par deste nó", req.para),
        ));
    }
    let label = validate_label(req.rotulo)?;

    // o envio conta como evento mesmo que a entrega falhe: o relógio já avançou
    let (event, msg) = st.node().send_event(req.para, label, now_ms());
    info!(no = event.no, relogio = event.relogio, para = req.para, id = %event.id, "envio");

    match st.peers.deliver(req.para, &msg).await {
        Ok(recebimento) => Ok(Json(SendResponse {
            envio: event,
            recebimento,
        })),
        Err(erro) => {
            warn!(para = req.para, id = %event.id, %erro, "mensagem não entregue");
            Err(ApiError {
                status: StatusCode::BAD_GATEWAY,
                body: json!({ "envio": event, "erro": format!("nó {}: {erro}", req.para) }),
            })
        }
    }
}

async fn receive(State(st): State<AppState>, Json(msg): Json<Message>) -> ApiResult<Json<Event>> {
    if !st.peers.contains(msg.de) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!("nó {} não é par deste nó", msg.de),
        ));
    }
    let event = st.node().receive(&msg, now_ms());
    info!(no = event.no, relogio = event.relogio, de = msg.de, recebido = msg.relogio, id = %event.id, "recebimento");
    Ok(Json(event))
}

// leitura dos registros não é mensagem do algoritmo: não avança relógio
async fn timeline(State(st): State<AppState>) -> Json<TimelineResponse> {
    let mut events: Vec<Event> = st.node().log().cloned().collect();
    let mut tasks = JoinSet::new();
    for id in st.peers.ids() {
        let peers = st.peers.clone();
        tasks.spawn(async move { (id, peers.fetch_log(id).await) });
    }

    let mut indisponiveis = BTreeMap::new();
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok((_, Ok(log))) => events.extend(log),
            Ok((id, Err(e))) => {
                indisponiveis.insert(id, e);
            }
            Err(e) => warn!(erro = %e, "tarefa de coleta abortada"),
        }
    }

    Json(TimelineResponse {
        linha: timeline::build(events),
        indisponiveis,
    })
}

fn validate_label(label: Option<String>) -> ApiResult<Option<String>> {
    match label {
        Some(l) if l.chars().count() > MAX_LABEL_LEN => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("rotulo deve ter até {MAX_LABEL_LEN} caracteres"),
        )),
        Some(l) if l.trim().is_empty() => Ok(None),
        other => Ok(other),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}
