use crate::model::Protocol;
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener},
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn identifier() -> Result<String, String> {
    let mut random = [0; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut random))
        .map_err(|e| e.to_string())?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn start() -> Result<String, String> {
    let mut child = Command::new(env::current_exe().map_err(|e| e.to_string())?)
        .arg("exit-canary")
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut hello = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut hello)
        .map_err(|e| e.to_string())?;
    if hello.is_empty() {
        return Err("落地验证端口启动失败".into());
    }
    Ok(hello.trim().into())
}

pub(crate) fn listen() -> Result<(), String> {
    let proof = identifier()?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    println!(
        "{} {proof}",
        listener.local_addr().map_err(|e| e.to_string())?.port()
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .map_err(|e| e.to_string())?;
                let mut buf = [0; 2048];
                if stream.read(&mut buf).unwrap_or(0) == 0 {
                    continue;
                }
                return write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{proof}",
                    proof.len()
                )
                .map_err(|e| e.to_string());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40))
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("落地验证超时".into())
}

pub(super) fn probe(proxy: SocketAddr, protocol: Protocol, port: u16) -> Result<String, String> {
    let scheme = match protocol {
        Protocol::Http => "http",
        Protocol::Socks5 => "socks5h",
    };
    let output = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--max-time",
            "10",
            "--max-filesize",
            "128",
            "--noproxy",
            "",
            "--proxytunnel",
            "--proxy",
        ])
        .arg(format!("{scheme}://{proxy}"))
        .arg(format!("http://127.0.0.1:{port}/"))
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("入口请求未能到达落地验证端口。请按链路逐跳核对连接地址、路由，以及主机防火墙和云安全组允许的来源与 TCP 端口。落地验证端口仅供落地机本机访问。".into());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
