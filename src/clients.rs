use crate::{
    bad_request,
    model::{Protocol, valid_dns},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{net::IpAddr, path::PathBuf};

const TEST_URL: &str = "https://www.gstatic.com/generate_204";
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Strategy {
    Backup,
    Latency,
}

impl Strategy {
    fn fallback_group(&self) -> &'static str {
        match self {
            Self::Latency => "url-test",
            Self::Backup => "fallback",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    protocol: Protocol,
    host: String,
    port: u16,
    #[serde(default)]
    tls: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    strategy: Strategy,
    entries: Vec<Entry>,
}

impl Profile {
    fn validate(&self) -> Result<(), String> {
        if self.entries.is_empty() {
            return Err("请至少选择一个入口".into());
        }
        for e in &self.entries {
            let ip = e.host.parse::<IpAddr>();
            if e.name.trim().is_empty()
                || e.port == 0
                || ip
                    .as_ref()
                    .is_ok_and(|i| i.is_unspecified() || i.is_multicast())
                || (ip.is_err() && !valid_dns(&e.host))
            {
                return Err(format!(
                    "{} 需要可供客户端连接的主机名或 IP，以及有效端口",
                    e.name
                ));
            }
            if e.tls && (e.protocol != Protocol::Http || ip.is_ok()) {
                return Err("HTTPS 入口需要 HTTP 协议和证书对应的域名".into());
            }
        }
        Ok(())
    }
    fn render(&self, format: &str) -> Result<String, String> {
        self.validate()?;
        let tags: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| format!("{} · {}", i + 1, e.name))
            .collect();
        match format {
            "mihomo" => self.render_mihomo(&tags),
            "sing-box" => self.render_sing_box(&tags),
            "shadowrocket" => Ok(self.render_shadowrocket(&tags)),
            _ => Err("未知订阅格式".into()),
        }
    }

    fn render_mihomo(&self, tags: &[String]) -> Result<String, String> {
        let mut proxies = Vec::with_capacity(tags.len());
        for (entry, tag) in self.entries.iter().zip(tags) {
            let mut proxy = json!({
                "name": tag,
                "type": entry.protocol,
                "server": entry.host,
                "port": entry.port,
            });
            if entry.tls {
                proxy["tls"] = true.into();
                proxy["sni"] = json!(entry.host);
            }
            proxies.push(proxy);
        }
        let group = json!({
            "name": "Zefra",
            "type": self.strategy.fallback_group(),
            "proxies": tags,
            "url": TEST_URL,
            "interval": 180,
            "lazy": false,
        });
        let config = json!({
            "mixed-port": 7890,
            "allow-lan": false,
            "mode": "rule",
            "proxies": proxies,
            "proxy-groups": [group],
            "rules": ["MATCH,Zefra"],
        });
        serde_yaml_ng::to_string(&config).map_err(|error| error.to_string())
    }

    fn render_sing_box(&self, tags: &[String]) -> Result<String, String> {
        let mut group = json!({"type": "selector", "tag": "Zefra", "outbounds": tags});
        if self.strategy == Strategy::Latency {
            group["type"] = "urltest".into();
            group["url"] = TEST_URL.into();
            group["interval"] = "3m".into();
        }
        let mut outbounds = vec![group];
        for (entry, tag) in self.entries.iter().zip(tags) {
            let mut outbound = json!({
                "tag": tag,
                "type": entry.protocol.native_name(),
                "server": entry.host,
                "server_port": entry.port,
            });
            if entry.tls {
                outbound["tls"] = json!({"enabled": true, "server_name": entry.host});
            }
            outbounds.push(outbound);
        }
        let config = json!({
            "inbounds": [{"type": "mixed", "listen": "127.0.0.1", "listen_port": 7890}],
            "outbounds": outbounds,
            "route": {"final": "Zefra"},
        });
        serde_json::to_string_pretty(&config).map_err(|error| error.to_string())
    }

    fn render_shadowrocket(&self, tags: &[String]) -> String {
        let mut lines = vec!["[Proxy]".to_owned()];
        let mut aliases = Vec::with_capacity(tags.len());
        for (entry, tag) in self.entries.iter().zip(tags) {
            let alias = shadowrocket_alias(tag);
            let protocol = match (entry.protocol, entry.tls) {
                (Protocol::Http, true) => "https",
                (Protocol::Http, false) => "http",
                (Protocol::Socks5, _) => "socks5",
            };
            lines.push(format!(
                "{alias} = {protocol}, {}, {}",
                entry.host, entry.port
            ));
            aliases.push(alias);
        }
        let group = self.strategy.fallback_group();
        let members = aliases.join(", ");
        lines.push(format!(
            "\n[Proxy Group]\nZefra = {group}, {members}, url={TEST_URL}, interval=180\n\n[Rule]\nFINAL,Zefra\n"
        ));
        lines.join("\n")
    }
}

fn shadowrocket_alias(tag: &str) -> String {
    tag.chars()
        .map(|c| {
            if c.is_control() || ",=#;[]".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

pub fn check_profile(bytes: &[u8]) -> Result<(), String> {
    let profile: Profile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    profile.validate()
}

type Failure = (StatusCode, String);
async fn convert(
    Path(format): Path<String>,
    Json(profile): Json<Profile>,
) -> Result<String, Failure> {
    profile.render(&format).map_err(bad_request)
}
async fn feed(
    State(path): State<Option<PathBuf>>,
    Path(format): Path<String>,
) -> Result<impl axum::response::IntoResponse, Failure> {
    let path = path.ok_or((StatusCode::NOT_FOUND, "尚未启用订阅发布".into()))?;
    let bytes = std::fs::read(path).map_err(|_| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "无法读取订阅发布文件".into(),
        )
    })?;
    let profile: Profile = serde_json::from_slice(&bytes).map_err(bad_request)?;
    let content = profile.render(&format).map_err(bad_request)?;
    let mime = if format == "sing-box" {
        "application/json"
    } else {
        "text/plain; charset=utf-8"
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store"),
        ],
        content,
    ))
}
pub fn routes(path: Option<PathBuf>) -> Router {
    let enabled = path.is_some();
    Router::new()
        .route("/clients/{format}", post(convert))
        .route("/subscriptions/{format}", get(feed))
        .route(
            "/subscriptions",
            get(move || async move { Json(Value::Bool(enabled)) }),
        )
        .with_state(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(strategy: Strategy) -> Profile {
        Profile {
            strategy,
            entries: vec![
                Entry {
                    name: "香港, A\n[Rule]".into(),
                    protocol: Protocol::Http,
                    host: "gateway.example".into(),
                    port: 443,
                    tls: true,
                },
                Entry {
                    name: "内网".into(),
                    protocol: Protocol::Socks5,
                    host: "fd00::2".into(),
                    port: 1080,
                    tls: false,
                },
            ],
        }
    }
    #[test]
    fn group_preserves_entry_order_and_strategy() {
        for strategy in [Strategy::Backup, Strategy::Latency] {
            let p = profile(strategy);
            let auto = p.strategy == Strategy::Latency;
            let yaml: Value = serde_yaml_ng::from_str(&p.render("mihomo").unwrap()).unwrap();
            let group = &yaml["proxy-groups"][0];
            assert_eq!(group["proxies"][0], yaml["proxies"][0]["name"]);
            assert_eq!(group["type"], if auto { "url-test" } else { "fallback" });
            let json: Value = serde_json::from_str(&p.render("sing-box").unwrap()).unwrap();
            assert_eq!(
                json["outbounds"][0]["type"],
                if auto { "urltest" } else { "selector" }
            );
            assert_eq!(
                json["outbounds"][0]["outbounds"][1],
                json["outbounds"][2]["tag"]
            );
            assert_eq!(
                json["outbounds"][1]["tls"]["server_name"],
                "gateway.example"
            );
            let conf = p.render("shadowrocket").unwrap();
            assert_eq!(conf.lines().filter(|l| *l == "[Rule]").count(), 1);
            assert!(conf.contains("= https, gateway.example, 443"));
        }
    }
    #[test]
    fn unknown_profile_and_entry_fields_report_the_offending_key() {
        let baseline = serde_json::to_value(profile(Strategy::Backup)).unwrap();
        for key in ["route", "tlss"] {
            let mut source = baseline.clone();
            if key == "route" {
                source[key] = json!({"rules": []});
            } else {
                let entry = &mut source["entries"][0];
                entry.as_object_mut().unwrap().remove("tls");
                entry[key] = json!(true);
            }
            let error = serde_json::from_value::<Profile>(source).err().unwrap();
            assert!(
                error
                    .to_string()
                    .contains(&format!("unknown field `{key}`"))
            );
        }
    }
    #[test]
    fn rejects_undialable_addresses_and_empty_lists() {
        let mut p = profile(Strategy::Latency);
        for host in ["0.0.0.0", "::", "a,b", "x\n[Rule]"] {
            p.entries[0].host = host.into();
            assert!(p.render("shadowrocket").is_err());
        }
        p.entries.clear();
        assert!(p.render("sing-box").is_err());
    }
}
