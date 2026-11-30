use crate::{
    bad_request,
    model::{Node, valid_dns},
};
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpListener},
    process::{Command, Stdio},
};
pub async fn ports(State(panel): State<SocketAddr>, Json(node): Json<Node>) -> Json<Vec<Value>> {
    Json(
        node.inbounds
            .iter()
            .map(|i| {
                let result = match TcpListener::bind(i.address()) {
                    Ok(_) => "当前可绑定".to_string(),
                    Err(e)
                        if e.kind() == ErrorKind::AddrInUse
                            && i.port == panel.port()
                            && (i.listen == panel.ip()
                                || (i.listen.is_ipv4() && i.listen.is_unspecified())) =>
                    {
                        "已被占用（Zefra 面板）".into()
                    }
                    Err(e) if e.kind() == ErrorKind::AddrInUse => "已被占用".into(),
                    Err(e) if e.kind() == ErrorKind::AddrNotAvailable => "地址不在本机".into(),
                    Err(e) => e.to_string(),
                };
                json!({"address":i.address(),"result":result})
            })
            .collect(),
    )
}
#[derive(Deserialize)]
pub struct TlsCheck {
    domain: String,
    port: u16,
}
pub fn check_sni(domain: &str, port: u16) -> Result<(), String> {
    if !valid_dns(domain) || domain.parse::<std::net::IpAddr>().is_ok() || port == 0 {
        return Err("请填写证书域名和有效端口".into());
    }
    let result = Command::new("timeout")
        .args([
            "6",
            "openssl",
            "s_client",
            "-connect",
            &format!("127.0.0.1:{port}"),
            "-servername",
            domain,
            "-verify_hostname",
            domain,
            "-verify_return_error",
            "-brief",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        let reason = String::from_utf8_lossy(&result.stderr);
        let detail = reason.lines().find(|l| {
            l.contains("verify error")
                || l.contains("certificate verify failed")
                || l.contains("Connection refused")
        });
        return Err(detail
            .unwrap_or("未能在 6 秒内完成受信任的 TLS 握手，请检查本机监听端口和证书")
            .to_string());
    }
    Ok(())
}
pub(crate) fn tls_permit() -> Result<tokio::sync::SemaphorePermit<'static>, (StatusCode, String)> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    SLOTS.try_acquire().map_err(|_| {
        (
            StatusCode::TOO_MANY_REQUESTS,
            "正在检查其他 TLS 入口，请稍后重试".to_owned(),
        )
    })
}
pub async fn tls(Json(input): Json<TlsCheck>) -> Result<&'static str, (StatusCode, String)> {
    let permit = tls_permit()?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        check_sni(&input.domain, input.port)
    })
    .await
    .map_err(bad_request)?
    .map_err(bad_request)?;
    Ok("TLS 握手成功，证书链和域名均通过验证")
}
