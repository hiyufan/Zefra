use std::{
    env,
    io::IsTerminal,
    net::SocketAddr,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            net::{SocketAddr as UnixAddr, UnixDatagram},
            process::CommandExt,
        },
    },
    path::PathBuf,
    process::Command,
};

pub(super) fn manage(action: &str, option: &str) -> Result<(), String> {
    // A foreground panel must keep the CLI PID and receive its terminal signals.
    let error = Command::new("sh")
        .args([
            "-c",
            include_str!("panel.sh"),
            "zefra-panel",
            action,
            option,
            include_str!("zefra-panel.service"),
        ])
        .exec();
    Err(error.to_string())
}

pub(super) fn open() -> Result<(), String> {
    let interactive = std::io::stdin().is_terminal();
    let installed = PathBuf::from(env::var_os("HOME").ok_or("缺少 HOME")?)
        .join(".local/share/zefra/bin/zefra")
        .is_file();
    if installed {
        return manage(if interactive { "menu" } else { "status" }, "");
    }
    if !interactive {
        println!("Zefra 尚未安装。请运行 zefra install，或用 zefra --help 查看命令。");
        return Ok(());
    }
    println!("首次安装 Zefra 网页面板。按回车选择默认内核 Shoes。");
    setup("default")
}

pub(super) fn setup(cores: &str) -> Result<(), String> {
    super::install("panel", cores)?;
    manage(
        if std::io::stdin().is_terminal() {
            "welcome"
        } else {
            "instructions"
        },
        "",
    )
}

/// Verify the actual UI before signalling the user service is ready.
pub(crate) async fn check_frontend(address: SocketAddr, html: &str) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let check = async {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        let request = format!("GET / HTTP/1.0\r\nHost: {address}\r\n\r\n");
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream
            .take(html.len() as u64 + 4096)
            .read_to_end(&mut response)
            .await?;
        Ok::<_, std::io::Error>(
            response.ends_with(html.as_bytes()) && response.starts_with(b"HTTP/1.0 200 "),
        )
    };
    if !tokio::time::timeout(std::time::Duration::from_secs(5), check)
        .await
        .map_err(|_| "面板首页请求超时")?
        .map_err(|e| e.to_string())?
    {
        return Err("面板首页核对失败".into());
    }
    notify_ready(address)
}

// Type=notify ties the advertised URL and database to the process that bound the listener.
fn notify_ready(address: SocketAddr) -> Result<(), String> {
    if env::var_os("ZEFRA_PANEL_SERVICE").as_deref() != Some("1".as_ref()) {
        return Ok(());
    }
    let name = env::var_os("NOTIFY_SOCKET").ok_or("面板服务缺少 NOTIFY_SOCKET")?;
    let destination = if let Some(name) = name.as_bytes().strip_prefix(b"@") {
        UnixAddr::from_abstract_name(name)
    } else {
        UnixAddr::from_pathname(name)
    }
    .map_err(|e| e.to_string())?;
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let db = crate::storage::database_path()?;
    let status = format!(
        "http://{address} · Zefra {} · 程序 {} · 数据库 {}",
        env!("CARGO_PKG_VERSION"),
        exe.display(),
        db.display()
    )
    .replace(['\r', '\n'], " ");
    UnixDatagram::unbound()
        .and_then(|s| s.send_to_addr(format!("READY=1\nSTATUS={status}").as_bytes(), &destination))
        .map(|_| ())
        .map_err(|e| e.to_string())
}
