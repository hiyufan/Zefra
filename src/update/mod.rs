mod install;
mod release;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{env, path::PathBuf, sync::Arc};
use tokio::sync::{Semaphore, watch};

pub(crate) use install::recover_startup;
type Restart = watch::Receiver<Option<PathBuf>>;
type Failure = (StatusCode, String);

#[derive(Clone)]
struct Updates {
    slot: Arc<Semaphore>,
    restart: watch::Sender<Option<PathBuf>>,
}

fn token() -> Option<String> {
    env::var("ZEFRA_UPDATE_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
}

fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "enabled": token().is_some()}))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Check {
    Unpublished,
    Current,
    Available { version: String, size: u64 },
}

async fn check(State(state): State<Updates>) -> Result<Json<Check>, Failure> {
    let permit = state.slot.try_acquire_owned().map_err(|_| busy())?;
    tokio::task::spawn_blocking(move || -> Result<_, String> {
        let _permit = permit;
        let result = match release::latest()? {
            None => Check::Unpublished,
            Some(r) => match r.package(env::consts::ARCH)? {
                Some(p) => Check::Available {
                    version: p.version.to_string(),
                    size: p.size,
                },
                None => Check::Current,
            },
        };
        Ok(Json(result))
    })
    .await
    .map_err(remote_error)?
    .map_err(remote_error)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: String,
}

async fn apply(
    State(state): State<Updates>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Result<StatusCode, Failure> {
    let expected = token().ok_or((
        StatusCode::FORBIDDEN,
        "请先在控制机配置 ZEFRA_UPDATE_TOKEN".into(),
    ))?;
    let supplied = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    if Sha256::digest(expected.as_bytes()) != Sha256::digest(supplied.as_bytes()) {
        return Err((StatusCode::UNAUTHORIZED, "更新管理口令不正确".into()));
    }
    let permit = state.slot.try_acquire_owned().map_err(|_| busy())?;
    if state.restart.borrow().is_some() {
        return Err(busy());
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let package = release::latest()
            .map_err(remote_error)?
            .map(|r| r.package(env::consts::ARCH))
            .transpose()
            .map_err(remote_error)?
            .flatten()
            .filter(|p| p.version.to_string() == request.version)
            .ok_or((
                StatusCode::CONFLICT,
                "可用版本已变化，请重新检查更新".into(),
            ))?;
        let path = install::stage(&package).map_err(remote_error)?;
        state.restart.send_replace(Some(path));
        Ok(StatusCode::ACCEPTED)
    })
    .await
    .map_err(remote_error)?
}

fn busy() -> Failure {
    (StatusCode::CONFLICT, "更新操作进行中".into())
}
fn remote_error(error: impl ToString) -> Failure {
    (StatusCode::BAD_GATEWAY, error.to_string())
}

pub(crate) fn routes() -> (Router, Restart) {
    let (send, receive) = watch::channel(None);
    let state = Updates {
        slot: Arc::new(Semaphore::new(1)),
        restart: send,
    };
    let routes = Router::new()
        .route("/panel/version", get(async || version()))
        .route("/panel/update/check", post(check))
        .route("/panel/update/apply", post(apply))
        .with_state(state);
    (routes, receive)
}

pub(crate) async fn serve(
    listener: tokio::net::TcpListener,
    routes: Router,
    restart: Restart,
) -> Result<(), String> {
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let mut shutdown = restart.clone();
    axum::serve(listener, routes)
        .with_graceful_shutdown(async move {
            let _ = shutdown.changed().await;
        })
        .await
        .map_err(|e| e.to_string())?;
    let path = restart.borrow().clone().ok_or("未收到重启请求")?;
    install::restart(&path, port)
}
