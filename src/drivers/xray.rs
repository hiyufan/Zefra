use crate::model::{Node, Protocol};
use serde_json::json;

pub fn render(node: &Node) -> Result<String, String> {
    let listeners = node.inbounds.iter().map(|entry| {
        let settings = match entry.protocol {
            Protocol::Socks5 => json!({"auth":"noauth"}),
            Protocol::Http => json!({}),
        };
        let mut listener = json!({"listen":entry.listen, "port":entry.port, "protocol":entry.protocol.native_name(), "settings":settings});
        let tag = entry.label();
        if entry.tag.is_some() || node.route_for(&tag).is_some() { listener["tag"] = json!(tag); }
        listener
    }).collect::<Vec<_>>();
    let mut outbounds = vec![json!({"protocol":"freedom","tag":"direct"})];
    outbounds.extend(node.outbounds.iter().map(|o| json!({
        "tag":o.tag, "protocol":o.protocol.native_name(), "settings":{"address":o.host,"port":o.port}
    })));
    let mut config = json!({"inbounds":listeners,"outbounds":outbounds});
    if !node.routes.is_empty() {
        let rules = node
            .routes
            .iter()
            .map(|r| json!({"type":"field","inboundTag":[r.inbound],"outboundTag":r.outbound}))
            .collect::<Vec<_>>();
        config["routing"] = json!({"rules":rules});
    }
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?
    ))
}
