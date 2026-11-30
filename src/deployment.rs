use crate::{drivers::Driver, model::Node};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_config(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

// Validation runs on the file that is subsequently renamed into place.
// The extension is significant for native validators that infer their input format.
pub fn write_config(content: &str, output: &Path, validator: Option<Driver>) -> io::Result<bool> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    if let Some(driver) = validator {
        builder.suffix(driver.config_suffix());
    }
    let mut tmp = builder.tempfile_in(parent)?;
    tmp.write_all(content.as_bytes())?;
    if let Some(driver) = validator {
        let (binary, args) = driver.check_command();
        let executable = std::env::var_os("HOME")
            .map(|home| {
                std::path::PathBuf::from(home)
                    .join(".local/share/zefra/bin")
                    .join(binary)
            })
            .filter(|path| path.is_file())
            .unwrap_or_else(|| binary.into());
        let result = Command::new(executable)
            .args(args)
            .arg(tmp.path())
            .stdin(Stdio::null())
            .output()
            .map_err(|e| io::Error::new(e.kind(), format!("无法运行 {binary}: {e}")))?;
        if !result.status.success() {
            let stderr = String::from_utf8_lossy(&result.stderr);
            let stdout = String::from_utf8_lossy(&result.stdout);
            return Err(io::Error::other(format!(
                "{binary} 校验失败 ({})\n{}\n{}",
                result.status,
                stderr.trim(),
                stdout.trim()
            )));
        }
        if read_config(output)?.as_deref() == Some(content.as_bytes()) {
            return Ok(false);
        }
    }
    tmp.as_file().sync_all()?;
    tmp.persist(output)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(true)
}

pub fn probe_port(address: SocketAddr) -> io::Result<()> {
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).map(drop)
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct ListenerObservation {
    port: u16,
    reachable: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
enum ObservationSchema {
    #[serde(rename = "zefra.node-observation/v1")]
    V1,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Observation {
    schema: ObservationSchema,
    pub node: String,
    driver: Driver,
    observed_at: u64,
    desired_sha256: String,
    disk_sha256: Option<String>,
    listeners: Vec<ListenerObservation>,
}

pub fn inspect(node: &Node, content: &str, output: &Path) -> io::Result<Observation> {
    let disk_sha256 = read_config(output)?.as_deref().map(revision);
    let listeners = node
        .inbounds
        .iter()
        .map(|i| ListenerObservation {
            port: i.port,
            reachable: probe_port(i.probe_address()).is_ok(),
        })
        .collect();
    let observed_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    Ok(Observation {
        schema: ObservationSchema::V1,
        node: node.name.clone(),
        driver: node.driver,
        observed_at: observed_at.try_into().map_err(io::Error::other)?,
        desired_sha256: revision(content.as_bytes()),
        disk_sha256,
        listeners,
    })
}

#[cfg(target_os = "linux")]
impl Observation {
    pub(crate) fn matches_deployment(&self) -> bool {
        self.disk_sha256.as_ref() == Some(&self.desired_sha256)
            && self.listeners.iter().all(|listener| listener.reachable)
    }
}
