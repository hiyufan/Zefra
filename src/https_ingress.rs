mod ranking;
pub(crate) use ranking::cli;

use crate::{bad_request, model::valid_dns};
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use serde::Deserialize;
use std::{collections::HashSet, env, fs, net::IpAddr, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ingress {
    node: String,
    inbound: String,
    port: u16,
    domains: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    node: String,
    inbound: String,
}

fn certificate_domain(host: &str) -> bool {
    valid_dns(host) && host.trim_end_matches('.').parse::<IpAddr>().is_err()
}

pub(crate) fn routes() -> Result<Router, String> {
    let catalog: Vec<Ingress> = match env::var_os("ZEFRA_HTTPS_CATALOG") {
        None => Vec::new(),
        Some(path) => {
            let bytes = fs::read(path).map_err(|e| format!("无法读取 HTTPS 入口目录：{e}"))?;
            serde_yaml_ng::from_slice(&bytes).map_err(|e| format!("HTTPS 入口目录格式错误：{e}"))?
        }
    };
    let mut entries = HashSet::new();
    for item in &catalog {
        let mut domains = HashSet::new();
        if item.node.trim().is_empty()
            || item.inbound.trim().is_empty()
            || item.port == 0
            || !entries.insert((&item.node, &item.inbound))
            || !(1..=6).contains(&item.domains.len())
            || item.domains.iter().any(|host| {
                !certificate_domain(host)
                    || !domains.insert(host.trim_end_matches('.').to_ascii_lowercase())
            })
        {
            return Err(format!(
                "{} / {} 的 HTTPS 入口配置无效，请检查名称、端口和 1–6 个不同的证书域名",
                item.node, item.inbound
            ));
        }
    }
    Ok(Router::new()
        .route("/workspace/https-rank", post(compare))
        .route("/workspace/sni-benchmark", post(common))
        .with_state(Arc::new(catalog)))
}

async fn compare(
    State(catalog): State<Arc<Vec<Ingress>>>,
    Json(selection): Json<Selection>,
) -> Result<Json<ranking::Comparison>, (StatusCode, String)> {
    let ingress = catalog.iter().find(|i| i.node == selection.node && i.inbound == selection.inbound)
        .ok_or_else(|| bad_request("此入口尚无候选域名。可手填 HTTPS 域名，或在控制机的 ZEFRA_HTTPS_CATALOG 中为此入口添加域名。"))?;
    ranking::rank(&ingress.domains, ingress.port, ranking::Tls::Default)
        .await
        .map(Json)
}

async fn common() -> Result<Json<ranking::Comparison>, (StatusCode, String)> {
    ranking::rank(&ranking::common_domains(), 443, ranking::Tls::V13)
        .await
        .map(Json)
}
