mod error;
pub mod prompt;

use crate::{bad_request, model::Machine};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Seek},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    host: String,
    user: Option<String>,
    port: Option<u16>,
    password: Option<String>,
    fingerprint: Option<String>,
    #[serde(default)]
    cores: Option<Vec<crate::drivers::Driver>>,
}
impl Login {
    fn validate(&self) -> Result<(), String> {
        crate::model::validate_ssh_target(&self.host, self.user.as_deref(), self.port)?;
        if self
            .password
            .as_ref()
            .is_some_and(|s| s.len() > 8192 || s.contains(['\r', '\n', '\0']))
        {
            return Err("此 SSH 密码格式不受支持".into());
        }
        Ok(())
    }
}
pub fn machine_info() -> Result<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let paths = env::var_os("PATH").unwrap_or_default();
    let managed = env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/zefra/bin"));
    let cores = ["xray", "sing-box", "shoes"]
        .into_iter()
        .filter(|core| {
            managed
                .iter()
                .cloned()
                .chain(env::split_paths(&paths))
                .any(|dir| {
                    fs::metadata(dir.join(core))
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                })
        })
        .map(str::to_owned)
        .collect();
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname").map_err(|e| e.to_string())?;
    serde_json::to_string(&Machine {
        hostname: hostname.trim().into(),
        platform: env::consts::OS.into(),
        arch: env::consts::ARCH.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        cores,
    })
    .map_err(|e| e.to_string())
}

const IDENTIFY: &str = r#"set -eu; uname -s; uname -m; p="$HOME/.local/share/zefra/bin/zefra"; if test -f "$p"; then sha256sum < "$p"; fi"#;
const STATUS: &str = r#"exec "$HOME/.local/share/zefra/bin/zefra" machine-info"#;
const INSTALL: &str = r#"set -eu
umask 077
dir="$HOME/.local/share/zefra/bin"
mkdir -p "$dir"
tmp=$(mktemp "$dir/.install-XXXXXXXX")
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
printf '%s  %s\n' 'EXPECTED_SHA256' "$tmp" | sha256sum -c --status || { echo ZEFRA_CHECKSUM >&2; exit 1; }
chmod 700 "$tmp"
"$tmp" machine-info >/dev/null || { echo ZEFRA_INCOMPATIBLE >&2; exit 1; }
mv -fT "$tmp" "$dir/zefra"
exec "$dir/zefra" machine-info"#;

async fn output(mut pipe: impl tokio::io::AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    (&mut pipe).take(65537).read_to_end(&mut data).await?;
    if data.len() > 65536 {
        return Err(io::Error::other("SSH 回包过大"));
    }
    Ok(data)
}
const OPENSSH_OPTIONS: &[&str] = &[
    "-T",
    "-x",
    "-a",
    "-o",
    "StrictHostKeyChecking=ask",
    "-o",
    "FingerprintHash=sha256",
    "-o",
    "BatchMode=no",
    "-o",
    "ControlPath=none",
    "-o",
    "UpdateHostKeys=no",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
    "PermitLocalCommand=no",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ConnectionAttempts=1",
    "-o",
    "NumberOfPasswordPrompts=1",
    "-o",
    "KbdInteractiveAuthentication=no",
];

async fn remote(
    login: &Login,
    ask: &prompt::Prompts,
    password_login: bool,
    cmd: &str,
    input: Option<File>,
) -> Result<Vec<u8>, String> {
    let mut ssh = Command::new("ssh");
    ssh.kill_on_drop(true).args(OPENSSH_OPTIONS).args([
        "-o",
        if password_login {
            "PreferredAuthentications=password"
        } else {
            "PreferredAuthentications=publickey"
        },
    ]);
    let isolated = password_login && operator_token().is_none();
    if isolated {
        ssh.args([
            "-F",
            "/dev/null",
            "-o",
            "UserKnownHostsFile=${ZEFRA_SSH_KNOWN_HOSTS}",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
        ])
        .env("ZEFRA_SSH_KNOWN_HOSTS", ask.known_hosts())
        .env_remove("SSH_AUTH_SOCK");
    }
    if let Some(user) = &login.user {
        ssh.arg("-l").arg(user);
    }
    if let Some(port) = login.port {
        ssh.arg("-p").arg(port.to_string());
    }
    ssh.arg("--")
        .arg(&login.host)
        .arg(cmd)
        .env_remove("ZEFRA_SSH_CONTROL_TOKEN")
        .env_remove("ZEFRA_UPDATE_TOKEN")
        .env_remove("ZEFRA_WORKSPACE_TOKEN")
        .env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SSH_ASKPASS", &ask.helper)
        .env(prompt::SOCKET, &ask.socket)
        .stdin(input.map_or_else(Stdio::null, Stdio::from))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ssh
        .spawn()
        .map_err(|e| format!("无法启动 OpenSSH 客户端：{e}"))?;
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (status, stdout, stderr) = tokio::time::timeout(
        Duration::from_secs(if cmd.contains(" install-cores ") {
            240
        } else {
            90
        }),
        async { tokio::try_join!(child.wait(), output(out), output(err)) },
    )
    .await
    .map_err(|_| "SSH 操作超时，请重新检查连接")?
    .map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(stdout);
    }
    let port = login.port.or_else(|| isolated.then_some(22));
    Err(error::RemoteFailure::from_stderr(&stderr).for_target(&login.host, port))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply {
    VerifyHost { fingerprint: String },
    Connected { machine: Machine, installed: bool },
}
async fn execute(mut login: Login, install: bool) -> Result<Reply, String> {
    login.validate()?;
    let has_password = login.password.as_ref().is_some_and(|s| !s.is_empty());
    let pinned_password_host =
        has_password && operator_token().is_none() && login.fingerprint.is_some();
    let ask = prompt::Prompts::new(login.password.take(), login.fingerprint.take())
        .map_err(|e| e.to_string())?;
    if login.cores.as_ref().is_some_and(|c| c.len() > 3) {
        return Err("最多选装三种内核".into());
    }
    let operation = async {
        let mut written = false;
        let cores = login
            .cores
            .take()
            .unwrap_or_else(|| vec![crate::drivers::Driver::Shoes]);
        let bytes = if install {
            let raw = remote(&login, &ask, has_password, IDENTIFY, None).await?;
            let mut lines = std::str::from_utf8(&raw)
                .map_err(|_| "无法读取机器架构")?
                .lines();
            if lines.next() != Some("Linux") {
                return Err("目前支持接入 Linux 机器".into());
            }
            let arch = match lines.next() {
                Some("x86_64") => "x86_64",
                Some("aarch64" | "arm64") => "aarch64",
                _ => return Err("目前支持 x86_64 和 aarch64 架构".into()),
            };
            let (file, sha) = tokio::task::spawn_blocking(move || artifact(arch))
                .await
                .map_err(|e| e.to_string())??;
            let existing = lines.next().and_then(|l| l.split_whitespace().next());
            if existing == Some(sha.as_str()) {
                remote(&login, &ask, has_password, STATUS, None).await?
            } else {
                written = true;
                remote(
                    &login,
                    &ask,
                    has_password,
                    &INSTALL.replace("EXPECTED_SHA256", &sha),
                    Some(file),
                )
                .await?
            }
        } else {
            remote(&login, &ask, has_password, STATUS, None).await?
        };
        let bytes = if install && !cores.is_empty() {
            let names: Vec<_> = cores.iter().map(|core| core.binary()).collect();
            let command = format!(
                r#"set -e; "$HOME/.local/share/zefra/bin/zefra" install-cores {} || {{ echo ZEFRA_CORE_INSTALL >&2; exit 1; }}; {}"#,
                names.join(","),
                STATUS
            );
            remote(&login, &ask, has_password, &command, None).await?
        } else {
            bytes
        };
        let machine =
            serde_json::from_slice(&bytes).map_err(|_| "远端节点工具返回了无法识别的状态")?;
        Ok(Reply::Connected {
            machine,
            installed: written,
        })
    }
    .await;
    if operation.is_err()
        && let Some(fingerprint) = ask.pending.lock().unwrap().take()
    {
        if pinned_password_host {
            return Err("SSH 主机密钥与已确认的指纹不符，连接已中止。".into());
        }
        return Ok(Reply::VerifyHost { fingerprint });
    }
    operation
}
fn artifact(arch: &str) -> Result<(File, String), String> {
    let path = if let Some(dir) = env::var_os("ZEFRA_AGENT_DIR") {
        PathBuf::from(dir)
            .join(format!("linux-{arch}"))
            .join("zefra")
    } else if env::consts::OS == "linux" && env::consts::ARCH == arch {
        env::current_exe().map_err(|e| e.to_string())?
    } else {
        return Err(format!(
            "请在 ZEFRA_AGENT_DIR/linux-{arch}/zefra 提供匹配架构的构建"
        ));
    };
    let mut file = File::open(path).map_err(|e| format!("无法打开节点安装包：{e}"))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
    file.rewind().map_err(|e| e.to_string())?;
    Ok((file, format!("{:x}", hasher.finalize())))
}

type Failure = (StatusCode, String);
async fn handle(
    slots: Arc<Semaphore>,
    headers: HeaderMap,
    login: Login,
    install: bool,
) -> Result<Json<Reply>, Failure> {
    let supplied = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    authorize(
        supplied,
        login.password.as_ref().is_some_and(|p| !p.is_empty()),
    )?;
    let _slot = slots.try_acquire().map_err(|_| {
        (
            StatusCode::TOO_MANY_REQUESTS,
            "正在处理其他连接，请稍后重试".into(),
        )
    })?;
    execute(login, install).await.map(Json).map_err(bad_request)
}
pub(crate) fn authorize(supplied: &str, password: bool) -> Result<(), Failure> {
    if let Some(expected) = operator_token() {
        if Sha256::digest(supplied.as_bytes()) != Sha256::digest(expected.as_bytes()) {
            return Err((StatusCode::UNAUTHORIZED, "SSH 管理口令不正确".into()));
        }
    } else if !password {
        return Err((
            StatusCode::FORBIDDEN,
            "使用控制机 SSH 身份需要先设置 ZEFRA_SSH_CONTROL_TOKEN，也可以使用目标机器的密码登录"
                .into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) struct Session {
    login: Login,
    prompts: prompt::Prompts,
    password: bool,
}
#[cfg(target_os = "linux")]
impl Session {
    pub(crate) fn new(
        host: String,
        user: Option<String>,
        port: Option<u16>,
        password: Option<String>,
        fingerprint: Option<String>,
    ) -> Result<Self, String> {
        let mut login = Login {
            host,
            user,
            port,
            password,
            fingerprint,
            cores: None,
        };
        login.validate()?;
        let password = login.password.as_ref().is_some_and(|p| !p.is_empty());
        if password && operator_token().is_none() && login.fingerprint.is_none() {
            return Err("请在节点清单核对 SSH 指纹后发布".into());
        }
        let prompts = prompt::Prompts::new(login.password.take(), login.fingerprint.take())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            login,
            prompts,
            password,
        })
    }
    pub(crate) async fn action(&self, req: crate::managed::Request) -> Result<String, String> {
        let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut input, &req).map_err(|e| e.to_string())?;
        input.rewind().map_err(|e| e.to_string())?;
        let data = remote(
            &self.login,
            &self.prompts,
            self.password,
            r#"exec "$HOME/.local/share/zefra/bin/zefra" managed-action"#,
            Some(input),
        )
        .await?;
        let reply: crate::managed::Reply =
            serde_json::from_slice(&data).map_err(|_| "请先更新节点工具")?;
        reply.result
    }
}
fn operator_token() -> Option<String> {
    env::var("ZEFRA_SSH_CONTROL_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
}
pub fn routes() -> Router {
    Router::new()
        .route(
            "/ssh/options",
            get(|| async {
                Json(serde_json::json!({"operator_token":operator_token().is_some()}))
            }),
        )
        .route(
            "/ssh/connect",
            post(|State(s), h, Json(l)| handle(s, h, l, true)),
        )
        .route(
            "/ssh/status",
            post(|State(s), h, Json(l)| handle(s, h, l, false)),
        )
        .with_state(Arc::new(Semaphore::new(4)))
}
