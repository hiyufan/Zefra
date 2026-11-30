use std::{env, process::Command};

pub(crate) fn install(mode: &str, selection: &str) -> Result<(), String> {
    let status = Command::new("sh")
        .args([
            "-c",
            include_str!("install.sh"),
            "zefra-install",
            mode,
            selection,
        ])
        .arg(env::current_exe().map_err(|e| e.to_string())?)
        .status()
        .map_err(|e| e.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or("安装失败，请检查下载、校验和解包工具".into())
}

mod panel;
pub(crate) use panel::check_frontend;
mod proof;
pub(crate) use proof::{identifier, listen};

use crate::{
    deployment,
    model::{Node, Protocol},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::SocketAddr,
    os::unix::process::CommandExt,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
    pub node: String,
    pub id: String,
    pub action: Action,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Action {
    Stage {
        config: Node,
    },
    Activate {
        config: Node,
    },
    Rollback,
    Canary,
    Probe {
        proxy: SocketAddr,
        protocol: Protocol,
        port: u16,
    },
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Reply {
    pub result: Result<String, String>,
}

fn checked_id(id: &str, length: usize) -> Result<(), String> {
    if id.len() == length && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("发布标识无效".into())
    }
}
fn service(action: &str, key: &str, id: &str) -> Command {
    let mut command = Command::new("sh");
    command.args([
        "-c",
        include_str!("service.sh"),
        "zefra-service",
        action,
        key,
        id,
    ]);
    command
}
pub(crate) fn run(key: &str) -> Result<(), String> {
    checked_id(key, 64)?;
    Err(service("run", key, "").exec().to_string())
}
fn change(action: &str, key: &str, id: &str, config: Option<&Node>) -> Result<String, String> {
    let mut cmd = service(action, key, id);
    let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
    if let Some(node) = config {
        use std::io::Seek;
        cmd.arg(node.driver.binary());
        input
            .write_all(node.driver.render(node)?.content.as_bytes())
            .and_then(|()| input.rewind())
            .map_err(|e| e.to_string())?;
    }
    let out = cmd.stdin(input).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "{action} 失败：{}",
            detail.chars().take(1500).collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}
fn activate(key: &str, id: &str, config: &Node) -> Result<String, String> {
    change("activate", key, id, None)?;
    let ext = config.driver.config_suffix().trim_start_matches('.');
    let path = std::path::PathBuf::from(env::var_os("HOME").ok_or("缺少 HOME")?)
        .join(".local/share/zefra/services")
        .join(key)
        .join(id)
        .join(format!("config.{ext}"));
    let artifact = config.driver.render(config)?;
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let running = service("running", key, id)
            .arg(ext)
            .output()
            .map_err(|e| e.to_string())?;
        if running.status.success() {
            let report =
                deployment::inspect(config, &artifact.content, &path).map_err(|e| e.to_string())?;
            if report.matches_deployment() {
                return serde_json::to_string(&report).map_err(|e| e.to_string());
            }
        }
        if Instant::now() >= until {
            return Err("未能确认活动进程、配置摘要和监听端口".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn execute(req: Request) -> Result<String, String> {
    checked_id(&req.id, 32)?;
    let key = deployment::revision(req.node.as_bytes());
    match req.action {
        Action::Stage { config } => change("stage", &key, &req.id, Some(&config)),
        Action::Activate { config } => activate(&key, &req.id, &config),
        Action::Rollback => change("rollback", &key, &req.id, None),
        Action::Canary => proof::start(),
        Action::Probe {
            proxy,
            protocol,
            port,
        } => proof::probe(proxy, protocol, port),
    }
}
pub(crate) fn worker() -> Result<(), String> {
    let request = serde_json::from_reader(std::io::stdin().lock().take(4 * 1024 * 1024))
        .map_err(|e| e.to_string())?;
    let reply = Reply {
        result: execute(request),
    };
    println!(
        "{}",
        serde_json::to_string(&reply).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub(crate) fn command(args: &[String]) -> Option<Result<(), String>> {
    Some(match args {
        [] => panel::open(),
        [cmd] if cmd == "install" => panel::setup("default"),
        [cmd, flag, cores] if cmd == "install" && flag == "--cores" => panel::setup(cores),
        [cmd]
            if matches!(
                cmd.as_str(),
                "start" | "stop" | "restart" | "logs" | "status" | "uninstall"
            ) =>
        {
            panel::manage(cmd, "")
        }
        [cmd, flag] if cmd == "uninstall" && flag == "--yes" => panel::manage(cmd, "--yes"),
        [cmd, cores] if cmd == "install-cores" => install("node", cores),
        [cmd] if cmd == "managed-action" => worker(),
        [cmd, key] if cmd == "run-managed" => run(key),
        [cmd] if cmd == "exit-canary" => listen(),
        _ => return None,
    })
}
