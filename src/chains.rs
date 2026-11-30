use crate::model::{Inbound, Node, Outbound, Protocol, Route};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub name: String,
    hops: Vec<Hop>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Hop {
    node: String,
    listen: IpAddr,
    port: u16,
    protocol: Protocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
}

impl Chain {
    #[cfg(target_os = "linux")]
    pub(crate) fn nodes(&self) -> impl Iterator<Item = &str> {
        self.hops.iter().map(|h| h.node.as_str())
    }
}
impl Hop {
    fn address_from_previous(&self) -> Result<String, String> {
        let host = self.host.clone().unwrap_or_else(|| self.listen.to_string());
        let invalid_ip = |ip: IpAddr| ip.is_unspecified() || ip.is_loopback() || ip.is_multicast();
        if self.listen.is_loopback()
            || self.listen.is_multicast()
            || host.trim().is_empty()
            || host.parse().is_ok_and(invalid_ip)
            || host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        {
            return Err(format!(
                "{} 需要其他机器可达的监听 IP 和连接地址",
                self.node
            ));
        }
        Ok(host)
    }
}

const MAX_CHAIN_NAME_BYTES: usize = 128;
const MAX_FLEET_HOPS: usize = 1024;

// Both limits apply before generating any tags. Each hop uses at most four tags.
fn check_expansion_budget(chains: &[Chain]) -> Result<(), String> {
    let mut remaining = MAX_FLEET_HOPS;
    for chain in chains {
        if chain.name.len() > MAX_CHAIN_NAME_BYTES {
            return Err(format!("链路名最多 {MAX_CHAIN_NAME_BYTES} 个 UTF-8 字节"));
        }
        remaining = remaining
            .checked_sub(chain.hops.len())
            .ok_or_else(|| format!("整份清单的链路合计最多 {MAX_FLEET_HOPS} 跳"))?;
    }
    Ok(())
}

// Compile each link into the preceding machine's outbound and the next machine's listener.
pub fn expand(chains: &[Chain], nodes: &mut [Node]) -> Result<(), String> {
    check_expansion_budget(chains)?;
    let positions: HashMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.name.clone(), i))
        .collect();
    let mut names = HashSet::new();
    for chain in chains {
        if chain.name.trim().is_empty() || !names.insert(&chain.name) || chain.hops.len() < 2 {
            return Err("链路需要唯一名称和至少两台机器".into());
        }
        let mut visited = HashSet::new();
        let inbound = format!("chain/{}", chain.name);
        let outbound = format!("next/{}", chain.name);
        for (i, hop) in chain.hops.iter().enumerate() {
            let index = positions
                .get(&hop.node)
                .ok_or_else(|| format!("链路 {} 引用了未知节点 {}", chain.name, hop.node))?;
            if !visited.insert(index) {
                return Err(format!("链路 {} 重复经过节点 {}", chain.name, hop.node));
            }
            if i == 0 && hop.host.is_some() {
                return Err("链路入口无需填写上一跳的连接地址".into());
            }
            let node = &mut nodes[*index];
            node.inbounds.push(Inbound {
                tag: Some(inbound.clone()),
                listen: hop.listen,
                port: hop.port,
                protocol: hop.protocol,
            });
            if let Some(next) = chain.hops.get(i + 1) {
                node.outbounds.push(Outbound {
                    tag: outbound.clone(),
                    protocol: next.protocol,
                    host: next.address_from_previous()?,
                    port: next.port,
                });
                node.routes.push(Route {
                    inbound: inbound.clone(),
                    outbound: outbound.clone(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::model::Fleet;

    const EXAMPLE: &str = include_str!("../examples/chain.yaml");

    #[test]
    fn two_nodes_with_a_separate_dial_address() {
        let source = EXAMPLE
            .replace("  - name: relay\n    driver: sing-box\n", "")
            .replace(
                "      - {node: relay, protocol: socks5, listen: 10.74.1.2, port: 11080}\n",
                "",
            )
            .replace("listen: 10.74.2.2", "listen: 0.0.0.0, host: exit.example");
        let fleet = Fleet::from_yaml(&source).unwrap().resolve().unwrap();
        assert_eq!(fleet.nodes.len(), 2);
        assert_eq!(fleet.nodes[0].outbounds[0].host, "exit.example");
        assert_eq!(
            fleet.nodes[0].outbounds[0].port,
            fleet.nodes[1].inbounds[0].port
        );
        assert!(fleet.nodes[1].routes.is_empty());
    }

    #[test]
    fn expansion_limits_cover_the_entire_fleet_before_mutation() {
        let mut fleet = Fleet::from_yaml(EXAMPLE).unwrap();
        let mut chain = fleet.chains.pop().unwrap();
        chain.name = "四".repeat(42) + "ab";
        assert_eq!(chain.name.len(), super::MAX_CHAIN_NAME_BYTES);
        assert!(super::check_expansion_budget(&[chain.clone()]).is_ok());
        chain.name.push('c');
        let before = fleet.nodes.clone();
        assert!(super::expand(&[chain.clone()], &mut fleet.nodes).is_err());
        assert!(fleet.nodes == before);

        chain.name = "first".into();
        chain
            .hops
            .resize(super::MAX_FLEET_HOPS / 2, chain.hops[0].clone());
        let mut second = chain.clone();
        second.name = "second".into();
        assert!(super::check_expansion_budget(&[chain.clone(), second.clone()]).is_ok());
        second.hops.push(second.hops[0].clone());
        let err = super::expand(&[chain, second], &mut fleet.nodes).unwrap_err();
        assert!(err.contains("合计"));
        assert!(fleet.nodes == before);
    }

    #[test]
    fn invalid_hops_are_rejected_before_rendering() {
        for source in [
            EXAMPLE.replace("node: exit", "node: relay"),
            EXAMPLE.replace("node: relay", "node: missing"),
            EXAMPLE.replace("10.74.2.2", "127.0.0.1"),
            EXAMPLE.replace("10.74.2.2", "0.0.0.0"),
            EXAMPLE.replace(
                "driver: xray",
                "driver: xray\n    inbounds: [{port: 18080, protocol: http}]",
            ),
        ] {
            assert!(Fleet::from_yaml(&source).unwrap().resolve().is_err());
        }
    }
}
