use crate::{
    drivers::Artifact,
    model::{Fleet, Node, Protocol},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq, Serialize)]
struct Upstream {
    protocol: Protocol,
    host: String,
    port: u16,
}

#[derive(PartialEq, Eq, Serialize)]
struct Path {
    protocol: Protocol,
    listen: std::net::SocketAddr,
    upstream: Option<Upstream>,
}

#[derive(Serialize)]
struct Line {
    inbound: String,
    before: Option<Path>,
    after: Option<Path>,
    changed: bool,
}

#[derive(Serialize)]
struct NativeChange {
    before: Option<Artifact>,
    after: Option<Artifact>,
}

#[derive(Serialize)]
pub struct NodePlan {
    node: String,
    status: &'static str,
    lines: Vec<Line>,
    native: Option<NativeChange>,
}

fn paths(node: &Node) -> BTreeMap<String, Path> {
    let routes: BTreeMap<_, _> = node
        .routes
        .iter()
        .map(|r| (&r.inbound, &r.outbound))
        .collect();
    let outbounds: BTreeMap<_, _> = node.outbounds.iter().map(|o| (&o.tag, o)).collect();
    node.inbounds
        .iter()
        .map(|i| {
            let tag = i.label();
            let upstream = routes
                .get(&tag)
                .and_then(|name| outbounds.get(*name))
                .map(|o| Upstream {
                    protocol: o.protocol,
                    host: o.host.clone(),
                    port: o.port,
                });
            (
                tag,
                Path {
                    protocol: i.protocol,
                    listen: i.address(),
                    upstream,
                },
            )
        })
        .collect()
}

fn plan_node(name: &str, before: Option<&Node>, after: Option<&Node>) -> Result<NodePlan, String> {
    let status = match (before, after) {
        (None, _) => "added",
        (_, None) => "removed",
        _ if before == after => "unchanged",
        _ => "modified",
    };
    let mut old = before.map(paths).unwrap_or_default();
    let mut new = after.map(paths).unwrap_or_default();
    let tags: BTreeSet<_> = old.keys().chain(new.keys()).cloned().collect();
    let lines = tags
        .into_iter()
        .map(|inbound| {
            let before = old.remove(&inbound);
            let after = new.remove(&inbound);
            Line {
                inbound,
                changed: before != after,
                before,
                after,
            }
        })
        .collect();
    let native = if status == "unchanged" {
        None
    } else {
        let render = |n: &Node| n.driver.render(n);
        let before = before.map(render).transpose()?;
        let after = after.map(render).transpose()?;
        (before != after).then_some(NativeChange { before, after })
    };
    Ok(NodePlan {
        node: name.into(),
        status,
        lines,
        native,
    })
}

// Both snapshots are validated, so an absent upstream means direct forwarding.
pub fn plan(before: &str, after: &str) -> Result<Vec<NodePlan>, String> {
    let before = Fleet::from_yaml(before)
        .and_then(Fleet::resolve)
        .map_err(|e| format!("当前清单：{e}"))?;
    let after = Fleet::from_yaml(after)
        .and_then(Fleet::resolve)
        .map_err(|e| format!("候选清单：{e}"))?;
    compare_nodes(&before.nodes, &after.nodes)
}

pub(crate) fn compare_nodes(before: &[Node], after: &[Node]) -> Result<Vec<NodePlan>, String> {
    let mut nodes = BTreeMap::new();
    for node in before {
        nodes.insert(&node.name, (Some(node), None));
    }
    for node in after {
        nodes.entry(&node.name).or_default().1 = Some(node);
    }
    nodes
        .into_iter()
        .map(|(name, (old, new))| plan_node(name, old, new))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = "
version: 1
nodes:
- name: gateway
  driver: shoes
  inbounds:
  - {tag: app, protocol: http, port: 1080}
  - {tag: web, protocol: socks5, port: 1081}
  - {tag: local, protocol: socks5, port: 1082}
  outbounds:
  - {tag: hk, protocol: http, host: old.example, port: 8080}
  routes:
  - {inbound: app, outbound: hk}
  - {inbound: web, outbound: hk}
- name: office
  driver: xray
  inbounds:
  - {protocol: http, port: 1080}
";

    #[test]
    fn shared_exit_changes_only_its_consumers() {
        let result = plan(SHARED, &SHARED.replace("old.example", "new.example")).unwrap();
        let gateway = &result[0];
        let changed: Vec<_> = gateway.lines.iter().filter(|l| l.changed).collect();
        assert_eq!(
            changed
                .iter()
                .map(|l| l.inbound.as_str())
                .collect::<Vec<_>>(),
            ["app", "web"]
        );
        for line in changed {
            assert_eq!(
                line.before
                    .as_ref()
                    .unwrap()
                    .upstream
                    .as_ref()
                    .unwrap()
                    .host,
                "old.example"
            );
            assert_eq!(
                line.after.as_ref().unwrap().upstream.as_ref().unwrap().host,
                "new.example"
            );
        }
        assert!(gateway.native.is_some());
        assert_eq!(result[1].status, "unchanged");
        assert!(result[1].native.is_none());
    }

    #[test]
    fn unused_outbound_can_change_artifact_without_changing_paths() {
        for (driver, writes_unused) in [("shoes", false), ("sing-box", true), ("xray", true)] {
            let before = SHARED.replace("driver: shoes", &format!("driver: {driver}"));
            let after = before.replace(
                "  routes:",
                "  - {tag: spare, protocol: http, host: spare.example, port: 80}\n  routes:",
            );
            let result = plan(&before, &after).unwrap();
            assert_eq!(result[0].status, "modified");
            assert_eq!(result[0].native.is_some(), writes_unused);
            assert!(result[0].lines.iter().all(|l| !l.changed));
        }
    }

    #[test]
    fn added_and_removed_nodes_have_one_sided_artifacts_and_lines() {
        let result = plan(SHARED, &SHARED.replace("name: office", "name: west")).unwrap();
        let (old, new) = (&result[1], &result[2]);
        assert_eq!((old.status, new.status), ("removed", "added"));
        assert!(old.native.as_ref().unwrap().after.is_none());
        assert!(new.native.as_ref().unwrap().before.is_none());
        assert!(old.lines[0].changed && old.lines[0].after.is_none());
        assert!(new.lines[0].changed && new.lines[0].before.is_none());
        assert!(plan(SHARED, &SHARED.replace("outbound: hk", "outbound: missing")).is_err());
    }
}
