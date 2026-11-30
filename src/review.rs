use crate::{
    bad_request,
    deployment::{Observation, revision},
    drivers::Driver,
    model::{Fleet, Inbound, Outbound, Route},
};
use axum::{Json, http::StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub struct ReviewRequest {
    manifest: String,
    reports: Vec<Observation>,
}

#[derive(Serialize)]
pub struct NodeReview {
    node: String,
    driver: Driver,
    inbounds: Vec<Inbound>,
    outbounds: Vec<Outbound>,
    routes: Vec<Route>,
    desired_sha256: String,
    observation: Option<Observation>,
}

pub async fn compare(
    Json(input): Json<ReviewRequest>,
) -> Result<Json<Vec<NodeReview>>, (StatusCode, String)> {
    let fleet = Fleet::from_yaml(&input.manifest).map_err(bad_request)?;
    Ok(Json(review(fleet, input.reports)?))
}

#[derive(Serialize)]
pub struct Workspace {
    fleet: Fleet,
    nodes: Vec<NodeReview>,
}

pub async fn workspace(
    Json(input): Json<ReviewRequest>,
) -> Result<Json<Workspace>, (StatusCode, String)> {
    let fleet = Fleet::from_yaml(&input.manifest).map_err(bad_request)?;
    let nodes = review(fleet.clone(), input.reports)?;
    Ok(Json(Workspace { fleet, nodes }))
}

fn review(
    fleet: Fleet,
    observations: Vec<Observation>,
) -> Result<Vec<NodeReview>, (StatusCode, String)> {
    let fleet = fleet.resolve().map_err(bad_request)?;
    let mut reports = BTreeMap::new();
    for report in observations {
        let name = report.node.clone();
        if reports.insert(name.clone(), report).is_some() {
            return Err(bad_request(format!("节点 {name} 有多份报告，请选取一份")));
        }
    }
    let mut rows = Vec::with_capacity(fleet.nodes.len());
    for node in fleet.nodes {
        let artifact = node.driver.render(&node).map_err(bad_request)?;
        rows.push(NodeReview {
            observation: reports.remove(&node.name),
            node: node.name,
            driver: node.driver,
            inbounds: node.inbounds,
            outbounds: node.outbounds,
            routes: node.routes,
            desired_sha256: revision(artifact.content.as_bytes()),
        });
    }
    if let Some(name) = reports.keys().next() {
        return Err(bad_request(format!("报告中的节点 {name} 不在当前清单中")));
    }
    Ok(rows)
}
