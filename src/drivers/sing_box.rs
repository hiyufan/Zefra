use crate::model::Node;
use serde_json::json;

pub fn render(node: &Node) -> Result<String, String> {
    let listeners = node.inbounds.iter().map(|entry| {
        let mut listener = json!({"listen":entry.listen,"listen_port":entry.port,"type":entry.protocol.native_name()});
        let tag = entry.label();
        if entry.tag.is_some() || node.route_for(&tag).is_some() { listener["tag"] = json!(tag); }
        listener
    }).collect::<Vec<_>>();
    let mut outbounds = vec![json!({"type":"direct","tag":"direct"})];
    outbounds.extend(node.outbounds.iter().map(|o| {
        json!({
            "tag":o.tag,"type":o.protocol.native_name(),"server":o.host,"server_port":o.port
        })
    }));
    let mut config = json!({"inbounds":listeners,"outbounds":outbounds});
    if !node.routes.is_empty() {
        let rules = node
            .routes
            .iter()
            .map(|r| json!({"inbound":[r.inbound],"action":"route","outbound":r.outbound}))
            .collect::<Vec<_>>();
        config["route"] = json!({"rules":rules,"final":"direct"});
    }
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?
    ))
}
