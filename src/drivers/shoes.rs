use crate::model::Node;
use serde_json::json;

pub fn render(node: &Node) -> Result<String, String> {
    let mut listeners = Vec::with_capacity(node.inbounds.len());
    for entry in &node.inbounds {
        let mut listener = json!({"address":entry.address().to_string(),"protocol":{"type":entry.protocol.native_name()}});
        if let Some(route) = node
            .route_for(&entry.label())
            .filter(|r| r.outbound != "direct")
        {
            let o = node
                .outbounds
                .iter()
                .find(|o| o.tag == route.outbound)
                .ok_or_else(|| format!("找不到出站 {}", route.outbound))?;
            let address = match o.host.parse::<std::net::Ipv6Addr>() {
                Ok(ip) => format!("[{ip}]:{}", o.port),
                Err(_) => format!("{}:{}", o.host, o.port),
            };
            listener["rules"] = json!([{"conditions":{"any_destination":true},"action":"allow",
                "client_chain":{"address":address,"protocol":{"type":o.protocol.native_name()}}}]);
        }
        listeners.push(listener);
    }
    serde_yaml_ng::to_string(&listeners).map_err(|e| e.to_string())
}
