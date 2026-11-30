use super::certificate_domain;
use crate::diagnostics::tls_permit;
use axum::http::StatusCode;
use serde::Serialize;
use std::{collections::HashSet, fs, process::Stdio};
use tokio::process::Command;

// Public HTTPS endpoints for an on-demand connectivity comparison on port 443.
const COMMON: &[&str] = &[
    "www.debian.org",
    "www.kernel.org",
    "www.mozilla.org",
    "www.wikipedia.org",
    "www.microsoft.com",
    "www.apple.com",
    "www.cloudflare.com",
    "www.python.org",
    "www.rust-lang.org",
    "www.ubuntu.com",
    "www.gnu.org",
    "www.freebsd.org",
    "github.com",
    "gitlab.com",
    "codeberg.org",
    "sourceforge.net",
    "www.docker.com",
    "kubernetes.io",
    "go.dev",
    "nodejs.org",
    "www.ruby-lang.org",
    "www.php.net",
    "www.postgresql.org",
    "sqlite.org",
    "www.apache.org",
    "nginx.org",
    "curl.se",
    "cmake.org",
    "www.ietf.org",
    "www.w3.org",
    "www.icann.org",
    "www.fastly.com",
    "www.digitalocean.com",
    "www.redhat.com",
    "www.opensuse.org",
    "fedoraproject.org",
];

pub(super) fn common_domains() -> Vec<String> {
    COMMON.iter().map(|domain| (*domain).to_owned()).collect()
}

#[derive(Clone, Copy)]
pub(super) enum Tls {
    Default,
    V13,
}

#[derive(Serialize)]
struct Measurement {
    domain: String,
    median_ms: Option<f64>,
    spread_ms: Option<f64>,
    http_version: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Comparison {
    port: u16,
    recommended: Option<String>,
    results: Vec<Measurement>,
}

async fn measure(host: &str, port: u16, tls: Tls) -> Result<(f64, String), String> {
    let mut command = Command::new("curl");
    command.arg("--disable");
    if matches!(tls, Tls::V13) {
        command.arg("--tlsv1.3");
    }
    let output = command
        .args([
            "--silent",
            "--head",
            "--output",
            "/dev/null",
            "--proto",
            "=https",
            "--noproxy",
            "*",
            "--max-time",
            "4",
            "--write-out",
            "%{time_appconnect} %{http_version}",
        ])
        .arg(format!("https://{host}:{port}/"))
        .env_remove("ZEFRA_WORKSPACE_TOKEN")
        .env_remove("ZEFRA_SSH_CONTROL_TOKEN")
        .env_remove("ZEFRA_UPDATE_TOKEN")
        .env_remove("SSLKEYLOGFILE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("无法运行 curl：{e}"))?;
    if !output.status.success() {
        let message = match output.status.code() {
            Some(6) => "域名解析失败",
            Some(7) => "无法连接端口",
            Some(28) => "连接或 HTTP 响应超时",
            Some(35) => "TLS 协商失败",
            Some(60) => "证书链或域名校验失败",
            _ => "TLS 连接或 HTTP 响应失败",
        };
        return Err(message.into());
    }
    let (seconds, http) = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|s| s.trim().split_once(' '))
        .ok_or("未取得 TLS 建连耗时")?;
    let ms = seconds
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .ok_or("未取得 TLS 建连耗时")?
        * 1000.0;
    Ok((ms, http.to_owned()))
}

async fn sample_group(domains: &[String], port: u16, tls: Tls) -> Vec<Measurement> {
    let mut samples = vec![Vec::new(); domains.len()];
    let mut results: Vec<_> = domains
        .iter()
        .map(|domain| Measurement {
            domain: domain.clone(),
            median_ms: None,
            spread_ms: None,
            http_version: None,
            error: None,
        })
        .collect();
    for _ in 0..3 {
        for (result, times) in results.iter_mut().zip(&mut samples) {
            if result.error.is_none() {
                match measure(&result.domain, port, tls).await {
                    Ok((ms, http)) => {
                        times.push(ms);
                        result.http_version = Some(http);
                    }
                    Err(error) => result.error = Some(error),
                }
            }
        }
    }
    for (result, times) in results.iter_mut().zip(&mut samples) {
        if times.len() == 3 {
            times.sort_by(f64::total_cmp);
            result.median_ms = Some(times[1]);
            result.spread_ms = Some(times[2] - times[0]);
        }
    }
    results
}

pub(super) async fn rank(
    domains: &[String],
    port: u16,
    tls: Tls,
) -> Result<Comparison, (StatusCode, String)> {
    let _permit = tls_permit()?;
    let mut results = if domains.len() > 1
        && let Ok(_second) = tls_permit()
    {
        let (left, right) = domains.split_at(domains.len().div_ceil(2));
        let (mut first, second) = tokio::join!(
            sample_group(left, port, tls),
            sample_group(right, port, tls)
        );
        first.extend(second);
        first
    } else {
        sample_group(domains, port, tls).await
    };
    results.sort_by(|a, b| {
        a.median_ms
            .unwrap_or(f64::INFINITY)
            .total_cmp(&b.median_ms.unwrap_or(f64::INFINITY))
    });
    let recommended = results
        .first()
        .filter(|r| r.median_ms.is_some())
        .map(|r| r.domain.clone());
    Ok(Comparison {
        port,
        recommended,
        results,
    })
}

fn read_domains(file: &str) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let mut seen = HashSet::new();
    let mut domains = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let host = line.split('#').next().unwrap_or_default().trim();
        if host.is_empty() {
            continue;
        }
        if !certificate_domain(host) {
            return Err(format!("第 {} 行需要单个证书域名", index + 1));
        }
        let domain = host.trim_end_matches('.').to_ascii_lowercase();
        if seen.insert(domain.clone()) {
            domains.push(domain);
        }
    }
    if domains.is_empty() {
        return Err("域名文件为空".into());
    }
    Ok(domains)
}

pub(crate) async fn cli(args: &[String]) -> Result<(), String> {
    let (domains, port) = match args {
        [] => (common_domains(), 443),
        [file] => (read_domains(file)?, 443),
        [file, port] => (
            read_domains(file)?,
            port.parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or("端口无效")?,
        ),
        _ => return Err("用法：zefra rank-sni [DOMAINS.txt [PORT]]".into()),
    };
    let report = rank(&domains, port, Tls::V13)
        .await
        .map_err(|(_, error)| error)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    if report.recommended.is_none() {
        return Err("没有域名完成三次 TLS 验证".into());
    }
    Ok(())
}
