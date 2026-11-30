use crate::drivers::Driver;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fleet {
    pub version: u32,
    pub nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chains: Vec<crate::chains::Chain>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub name: String,
    pub driver: Driver,
    #[serde(default)]
    pub inbounds: Vec<Inbound>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outbounds: Vec<Outbound>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Inbound {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default = "loopback", skip_serializing_if = "is_loopback_default")]
    pub listen: IpAddr,
    pub protocol: Protocol,
    pub port: u16,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Socks5,
    Http,
}

fn loopback() -> IpAddr {
    Ipv4Addr::LOCALHOST.into()
}
fn is_loopback_default(ip: &IpAddr) -> bool {
    *ip == loopback()
}

impl Inbound {
    pub fn label(&self) -> String {
        self.tag
            .clone()
            .unwrap_or_else(|| format!("in-{}", self.port))
    }

    pub fn address(&self) -> SocketAddr {
        SocketAddr::new(self.listen, self.port)
    }

    pub fn probe_address(&self) -> SocketAddr {
        let mut address = self.address();
        if self.listen.is_unspecified() {
            address.set_ip(if self.listen.is_ipv4() {
                loopback()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            });
        }
        address
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Outbound {
    pub tag: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub inbound: String,
    pub outbound: String,
}

impl Protocol {
    pub fn native_name(self) -> &'static str {
        match self {
            Self::Socks5 => "socks",
            Self::Http => "http",
        }
    }
}

pub fn valid_dns(host: &str) -> bool {
    let domain = host.strip_suffix('.').unwrap_or(host);
    domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

impl Node {
    pub fn route_for(&self, tag: &str) -> Option<&Route> {
        self.routes.iter().find(|r| r.inbound == tag)
    }

    fn validate_routing(&self) -> Result<(), String> {
        let mut inbound_tags = HashSet::new();
        for inbound in &self.inbounds {
            let tag = inbound.label();
            if tag.trim().is_empty() || !inbound_tags.insert(tag.clone()) {
                return Err(format!("{} 的入站名称为空或重复：{tag}", self.name));
            }
        }
        let mut outbound_tags = HashSet::from(["direct"]);
        for outbound in &self.outbounds {
            let tag = outbound.tag.as_str();
            if tag.trim().is_empty() || !outbound_tags.insert(tag) {
                return Err(format!("出站名称为空、重复或为保留名称 direct：{tag}"));
            }
            let host = &outbound.host;
            if outbound.port == 0 || (host.parse::<IpAddr>().is_err() && !valid_dns(host)) {
                return Err(format!("出站 {tag} 需要有效的主机名或 IP 地址及端口"));
            }
        }
        let mut assigned = HashSet::new();
        for route in &self.routes {
            if !inbound_tags.contains(&route.inbound)
                || !outbound_tags.contains(route.outbound.as_str())
            {
                return Err(format!(
                    "路由引用了不存在的入站或出站：{} → {}",
                    route.inbound, route.outbound
                ));
            }
            if !assigned.insert(&route.inbound) {
                return Err(format!("入站 {} 已有路由", route.inbound));
            }
        }
        Ok(())
    }
}

impl Fleet {
    pub fn from_yaml(text: &str) -> Result<Self, String> {
        serde_yaml_ng::from_str(text).map_err(|e| e.to_string())
    }

    pub fn resolve(mut self) -> Result<Self, String> {
        self.validate_nodes(self.chains.is_empty())?;
        if !self.chains.is_empty() {
            crate::chains::expand(&self.chains, &mut self.nodes)?;
            self.validate_nodes(true)?;
            self.chains.clear();
        }
        Ok(self)
    }

    fn validate_nodes(&self, require_inbound: bool) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("不支持的声明版本 {}", self.version));
        }
        if self.nodes.is_empty() {
            return Err("请至少添加一个节点".into());
        }
        let mut names = HashSet::new();
        for node in &self.nodes {
            if node.name.trim().is_empty() || !names.insert(&node.name) {
                return Err(format!("节点名称为空或重复：{}", node.name));
            }
            if require_inbound && node.inbounds.is_empty() {
                return Err(format!("{} 缺少入站", node.name));
            }
            node.validate_routing()?;
            let mut ports = HashSet::new();
            for inbound in &node.inbounds {
                if inbound.port == 0 || !ports.insert(inbound.port) {
                    return Err(format!("{} 的端口无效或重复：{}", node.name, inbound.port));
                }
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Machine {
    pub(crate) hostname: String,
    pub(crate) platform: String,
    pub(crate) arch: String,
    pub(crate) version: String,
    pub(crate) cores: Vec<String>,
}

pub(crate) fn validate_ssh_target(
    host: &str,
    user: Option<&str>,
    port: Option<u16>,
) -> Result<(), String> {
    if !(valid_dns(host) || host.parse::<IpAddr>().is_ok()) {
        return Err("请输入 SSH 主机名、别名或 IP".into());
    }
    if user.is_some_and(|s| {
        s.is_empty()
            || s.starts_with('-')
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    }) || port == Some(0)
    {
        return Err("SSH 用户或端口无效".into());
    }
    Ok(())
}
