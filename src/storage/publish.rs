use super::{Auth, Database, Failure, Workspace, internal};
use crate::{
    bad_request,
    deployment::{Observation, revision},
    managed::{self, Action, Request},
    model::{Fleet, Node},
    ssh::Session,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
};

#[derive(Deserialize)]
struct Name {
    chain: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    chain: String,
    revision: i64,
    #[serde(default)]
    passwords: HashMap<String, String>,
    restore: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    pub(super) chain: String,
    id: String,
    revision: i64,
    status: String,
    message: String,
    nodes: Vec<Hop>,
    #[serde(default)]
    workspace_revision: Option<i64>,
}
#[derive(Serialize, Deserialize)]
struct Hop {
    node: String,
    target: String,
    phase: String,
    previous: Option<String>,
    active: Option<String>,
    switched: bool,
    #[serde(default)]
    report: Option<Observation>,
}

fn lock() -> Result<File, Failure> {
    let mut path = super::database::path().map_err(internal)?.into_os_string();
    path.push(".publish.lock");
    let file = OpenOptions::new()
        .mode(0o600)
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(internal)?;
    file.try_lock()
        .map_err(|_| (StatusCode::CONFLICT, "已有链路正在发布或恢复".into()))?;
    Ok(file)
}
fn selected(ws: &Workspace, chain: &str) -> Result<Vec<Node>, Failure> {
    let fleet = Fleet::from_yaml(&ws.manifest).map_err(bad_request)?;
    let names: Vec<_> = fleet
        .chains
        .iter()
        .find(|c| c.name == chain)
        .ok_or_else(|| bad_request("找不到已保存的链路"))?
        .nodes()
        .map(str::to_owned)
        .collect();
    let mut nodes: HashMap<_, _> = fleet
        .resolve()
        .map_err(bad_request)?
        .nodes
        .into_iter()
        .map(|n| (n.name.clone(), n))
        .collect();
    names
        .iter()
        .map(|name| {
            nodes
                .remove(name)
                .ok_or_else(|| bad_request("链路引用无效"))
        })
        .collect()
}

fn connect(
    ws: &Workspace,
    names: &[String],
    input: &mut Publish,
    token: &str,
) -> Result<(Vec<Hop>, Vec<Session>), Failure> {
    let mut hops = Vec::new();
    let mut sessions = Vec::new();
    for name in names {
        let b = ws
            .machines
            .iter()
            .find(|b| &b.node == name)
            .ok_or_else(|| bad_request(format!("{name} 尚未绑定 SSH")))?;
        let password = match b.auth {
            Auth::Key => None,
            Auth::Password => Some(
                input
                    .passwords
                    .remove(name)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| bad_request(format!("{name} 需要 SSH 密码")))?,
            ),
        };
        crate::ssh::authorize(token, password.is_some())?;
        let target = revision(
            &serde_json::to_vec(&(&b.host, &b.user, b.port, &b.fingerprint, &b.auth))
                .map_err(internal)?,
        );
        sessions.push(
            Session::new(
                b.host.clone(),
                b.user.clone(),
                b.port,
                password,
                b.fingerprint.clone(),
            )
            .map_err(bad_request)?,
        );
        hops.push(Hop {
            node: name.clone(),
            target,
            phase: "未发布".into(),
            previous: None,
            active: None,
            switched: false,
            report: None,
        });
    }
    Ok((hops, sessions))
}

impl Receipt {
    async fn call(&self, sessions: &[Session], i: usize, action: Action) -> Result<String, String> {
        sessions[i]
            .action(Request {
                node: self.nodes[i].node.clone(),
                id: self.id.clone(),
                action,
            })
            .await
            .map_err(|e| format!("{}：{e}", self.nodes[i].node))
    }
    async fn revert(&mut self, db: &Database, sessions: &[Session]) -> Result<(), Failure> {
        self.status = "恢复中".into();
        db.record(self)?;
        for i in 0..self.nodes.len() {
            if !self.nodes[i].switched {
                continue;
            }
            match self.call(sessions, i, Action::Rollback).await {
                Ok(active) => {
                    self.nodes[i].active = Some(active);
                    self.nodes[i].phase = "已恢复".into();
                    self.nodes[i].switched = false;
                }
                Err(e) => {
                    self.nodes[i].phase = e;
                    self.nodes[i].active = None;
                }
            }
            db.record(self)?;
        }
        self.status = if self.nodes.iter().any(|h| h.switched) {
            "需要恢复"
        } else {
            "已撤回"
        }
        .into();
        db.record(self)
    }
    async fn deploy(
        &mut self,
        db: &Database,
        sessions: &[Session],
        nodes: &[Node],
    ) -> Result<(), String> {
        for (i, node) in nodes.iter().enumerate() {
            let previous = self
                .call(
                    sessions,
                    i,
                    Action::Stage {
                        config: node.clone(),
                    },
                )
                .await?;
            let h = &mut self.nodes[i];
            h.previous = Some(previous.clone());
            h.active = Some(previous);
            h.phase = "预检通过".into();
            db.record(self).map_err(|e| e.1)?;
        }
        for i in (0..nodes.len()).rev() {
            self.nodes[i].switched = true;
            self.nodes[i].phase = "切换中".into();
            self.nodes[i].active = None;
            db.record(self).map_err(|e| e.1)?;
            let active = self
                .call(
                    sessions,
                    i,
                    Action::Activate {
                        config: nodes[i].clone(),
                    },
                )
                .await?;
            self.nodes[i].report =
                Some(serde_json::from_str(&active).map_err(|_| "无法解析节点核对回执")?);
            self.nodes[i].active = Some(self.id.clone());
            self.nodes[i].phase = "服务运行，端口可达".into();
            db.record(self).map_err(|e| e.1)?;
        }
        let hello = self.call(sessions, nodes.len() - 1, Action::Canary).await?;
        let (port, proof) = hello.split_once(' ').ok_or("落地节点未返回验证信息")?;
        let tag = format!("chain/{}", self.chain);
        let entry = nodes[0]
            .inbounds
            .iter()
            .find(|i| i.tag.as_deref() == Some(&tag))
            .ok_or("入口配置缺失")?;
        let actual = self
            .call(
                sessions,
                0,
                Action::Probe {
                    proxy: entry.probe_address(),
                    protocol: entry.protocol,
                    port: port.parse().map_err(|_| "落地验证端口无效")?,
                },
            )
            .await?;
        if actual != proof || proof.len() != 32 {
            return Err("落地响应与本次随机凭证不匹配".into());
        }
        Ok(())
    }
}

fn sync_reports(db: &Database, receipt: &mut Receipt, ws: Workspace, revision: i64) {
    match db.save(super::Save {
        revision,
        workspace: ws,
    }) {
        Ok(next) => receipt.workspace_revision = Some(next),
        Err((_, reason)) => receipt
            .message
            .push_str(&format!("；工作区报告未同步：{reason}")),
    }
}

async fn execute(
    db: Database,
    mut input: Publish,
    token: String,
) -> Result<Json<Receipt>, Failure> {
    let _lock = lock()?;
    let snap = db.read()?;
    if snap.revision != input.revision {
        return Err((StatusCode::CONFLICT, "工作区已变化，请刷新后重试".into()));
    }
    let mut ws = snap
        .workspace
        .ok_or_else(|| bad_request("请先保存工作区"))?;
    let last = db.receipt(&input.chain)?;
    if let Some(id) = &input.restore {
        let mut receipt = last
            .filter(|r| &r.id == id)
            .ok_or_else(|| bad_request("发布记录已变化"))?;
        let names = receipt
            .nodes
            .iter()
            .map(|h| h.node.clone())
            .collect::<Vec<_>>();
        let (targets, sessions) = connect(&ws, &names, &mut input, &token)?;
        if targets
            .iter()
            .zip(&receipt.nodes)
            .any(|(a, b)| a.target != b.target)
        {
            return Err(bad_request("SSH 绑定已变化，请核对原机器"));
        }
        receipt.message = "请求恢复本次发布前的版本".into();
        receipt.revert(&db, &sessions).await?;
        let before = ws.reports.len();
        ws.reports.retain(|report| {
            !receipt
                .nodes
                .iter()
                .any(|h| !h.switched && h.report.as_ref() == Some(report))
        });
        receipt.workspace_revision = None;
        if ws.reports.len() != before {
            sync_reports(&db, &mut receipt, ws, snap.revision);
        }
        db.record(&receipt)?;
        return Ok(Json(receipt));
    }
    if last
        .as_ref()
        .is_some_and(|r| matches!(r.status.as_str(), "发布中" | "恢复中" | "需要恢复"))
    {
        return Err((StatusCode::CONFLICT, "上次发布尚未完成，请先恢复".into()));
    }
    let nodes = selected(&ws, &input.chain)?;
    let names = nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    let (hops, sessions) = connect(&ws, &names, &mut input, &token)?;
    let mut receipt = Receipt {
        chain: input.chain,
        id: managed::identifier().map_err(internal)?,
        revision: snap.revision,
        status: "发布中".into(),
        message: String::new(),
        nodes: hops,
        workspace_revision: None,
    };
    db.record(&receipt)?;
    match receipt.deploy(&db, &sessions, &nodes).await {
        Ok(()) => {
            receipt.status = "已验证".into();
            receipt.message = "入口代理请求已取得落地机本次生成的随机响应".into();
            ws.reports.retain(|r| !names.contains(&r.node));
            ws.reports
                .extend(receipt.nodes.iter().filter_map(|h| h.report.clone()));
            sync_reports(&db, &mut receipt, ws, snap.revision);
            db.record(&receipt)?;
        }
        Err(e) => {
            receipt.message = e;
            receipt.revert(&db, &sessions).await?;
        }
    }
    Ok(Json(receipt))
}

async fn publish(
    State(db): State<Database>,
    headers: HeaderMap,
    Json(input): Json<Publish>,
) -> Result<Json<Receipt>, Failure> {
    let token = headers
        .get("x-zefra-ssh-token")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_owned();
    // Continue rollback if the browser disconnects during a release.
    tokio::spawn(execute(db, input, token))
        .await
        .map_err(internal)?
}
pub(super) fn routes() -> Router<Database> {
    Router::new().route(
        "/workspace/publish",
        post(publish).get(
            |State(db): State<Database>, Query(name): Query<Name>| async move {
                Ok::<_, Failure>((
                    [("cache-control", "no-store")],
                    Json(db.receipt(&name.chain)?),
                ))
            },
        ),
    )
}
