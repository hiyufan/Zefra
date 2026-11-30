mod database;
#[cfg(target_os = "linux")]
pub(crate) use database::path as database_path;
#[cfg(target_os = "linux")]
mod publish;

use crate::{
    bad_request,
    changes::{NodePlan, compare_nodes},
    deployment::Observation,
    model::{Fleet, Machine, validate_ssh_target},
};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use database::Database;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, env, sync::Arc};

type Failure = (StatusCode, String);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    manifest: String,
    filename: String,
    source: String,
    #[serde(default)]
    edited: bool,
    reports: Vec<Observation>,
    #[serde(default)]
    machines: Vec<Binding>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Binding {
    node: String,
    host: String,
    user: Option<String>,
    port: Option<u16>,
    auth: Auth,
    fingerprint: Option<String>,
    checked_at: u64,
    machine: Machine,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Auth {
    Password,
    Key,
}

impl Workspace {
    fn validate(&self) -> Result<Fleet, String> {
        let fleet = Fleet::from_yaml(&self.manifest)?.resolve()?;
        let nodes: HashSet<_> = fleet.nodes.iter().map(|n| n.name.as_str()).collect();
        let mut bound = HashSet::new();
        for binding in &self.machines {
            if !nodes.contains(binding.node.as_str()) || !bound.insert(&binding.node) {
                return Err(format!("SSH 绑定中的节点缺失或重复：{}", binding.node));
            }
            validate_ssh_target(&binding.host, binding.user.as_deref(), binding.port)?;
        }
        let mut reported = HashSet::new();
        for report in &self.reports {
            if !nodes.contains(report.node.as_str()) || !reported.insert(&report.node) {
                return Err(format!("部署报告中的节点缺失或重复：{}", report.node));
            }
        }
        Ok(fleet)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    revision: i64,
    workspace: Workspace,
}

#[derive(Serialize)]
struct Snapshot {
    revision: i64,
    workspace: Option<Workspace>,
}

async fn read(State(db): State<Database>) -> Result<impl IntoResponse, Failure> {
    let snapshot = tokio::task::spawn_blocking(move || db.read())
        .await
        .map_err(internal)??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(snapshot)))
}

#[derive(Serialize)]
struct RestorePreview {
    revision: i64,
    nodes: Vec<NodePlan>,
    current_machines: Vec<Binding>,
    current_reports: usize,
}

async fn preview_restore(
    State(db): State<Database>,
    Json(candidate): Json<Workspace>,
) -> Result<Json<RestorePreview>, Failure> {
    tokio::task::spawn_blocking(move || {
        let desired = candidate.validate().map_err(bad_request)?;
        let snapshot = db.read()?;
        let (nodes, current_machines, current_reports) = match snapshot.workspace {
            Some(current) => (
                current.validate().map_err(internal)?.nodes,
                current.machines,
                current.reports.len(),
            ),
            None => (Vec::new(), Vec::new(), 0),
        };
        Ok(Json(RestorePreview {
            revision: snapshot.revision,
            nodes: compare_nodes(&nodes, &desired.nodes).map_err(bad_request)?,
            current_machines,
            current_reports,
        }))
    })
    .await
    .map_err(internal)?
}

async fn save(State(db): State<Database>, Json(input): Json<Save>) -> Result<Json<i64>, Failure> {
    tokio::task::spawn_blocking(move || {
        input.workspace.validate().map_err(bad_request)?;
        db.save(input).map(Json)
    })
    .await
    .map_err(internal)?
}

fn internal(error: impl std::fmt::Display) -> Failure {
    eprintln!("SQLite 工作区：{error}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "无法读写工作区，请查看面板日志".into(),
    )
}

async fn authenticate(State(expected): State<Arc<[u8; 32]>>, req: Request, next: Next) -> Response {
    let supplied = req
        .headers()
        .get(header::AUTHORIZATION)
        .map(|h| h.as_bytes())
        .unwrap_or_default();
    if Sha256::digest(supplied).as_slice() != expected.as_slice() {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Basic realm=\"Zefra workspace\"")],
            "请使用 zefra 用户和工作区口令登录",
        )
            .into_response();
    }
    next.run(req).await
}

pub(crate) fn routes() -> Result<Router, String> {
    let db = Database::open(database::path()?)?;
    let routes = Router::new()
        .route("/workspace", get(read).post(save))
        .route("/workspace/restore-preview", post(preview_restore));
    #[cfg(target_os = "linux")]
    let routes = routes.merge(publish::routes());
    let routes = routes.with_state(db).merge(crate::https_ingress::routes()?);
    match env::var("ZEFRA_WORKSPACE_TOKEN") {
        Ok(token) if !token.is_empty() => {
            let basic = format!("Basic {}", STANDARD.encode(format!("zefra:{token}")));
            let expected: [u8; 32] = Sha256::digest(basic.as_bytes()).into();
            Ok(routes.layer(from_fn_with_state(Arc::new(expected), authenticate)))
        }
        Err(env::VarError::NotPresent) => Ok(routes),
        _ => Err("ZEFRA_WORKSPACE_TOKEN 必须是非空的 UTF-8 口令".into()),
    }
}
