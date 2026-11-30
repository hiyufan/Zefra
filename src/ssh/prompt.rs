// OpenSSH invokes this same binary as SSH_ASKPASS. A private socket keeps the
// password out of argv, child environments, files, and the public HTTP response.
use std::{
    env,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    task::JoinHandle,
};
pub const SOCKET: &str = "ZEFRA_ASKPASS_SOCKET";

pub fn answer(socket: PathBuf, prompt: &str) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(prompt.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.take(8193).read_to_end(&mut reply)?;
    if reply.is_empty() {
        return Err(io::Error::other("no interactive answer"));
    }
    io::stdout().write_all(&reply)
}
fn key(prompt: &str) -> Option<&str> {
    if !prompt.contains("Are you sure you want to continue connecting") {
        return None;
    }
    let hash = prompt.lines().find_map(|s| {
        s.split_once(" key fingerprint is")
            .map(|(_, v)| v.trim_start_matches(':').trim().trim_end_matches('.'))
    })?;
    let digest = hash.strip_prefix("SHA256:")?;
    (digest.len() == 43
        && digest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')))
    .then_some(hash)
}
fn prompt_reply<'a>(
    text: &str,
    password: Option<&'a str>,
    approved: Option<&str>,
    pending: &Mutex<Option<String>>,
) -> &'a str {
    if let Some(hash) = key(text) {
        if approved == Some(hash) {
            return "yes";
        }
        *pending.lock().unwrap() = Some(hash.to_owned());
        return "no";
    }
    if text.trim_end().ends_with("'s password:") && !text.contains('\n') {
        return password.unwrap_or("");
    }
    ""
}

pub struct Prompts {
    dir: tempfile::TempDir,
    pub socket: PathBuf,
    pub helper: PathBuf,
    pub pending: Arc<Mutex<Option<String>>>,
    worker: JoinHandle<()>,
}
impl Prompts {
    pub fn known_hosts(&self) -> PathBuf {
        self.dir.path().join("known_hosts")
    }
    pub fn new(password: Option<String>, approved: Option<String>) -> io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("zefra-ask-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()?;
        let socket = dir.path().join("ask");
        let listener = UnixListener::bind(&socket)?;
        let pending = Arc::new(Mutex::new(None));
        let record = pending.clone();
        let helper = env::current_exe()?;
        let worker = tokio::spawn(async move {
            while let Ok((mut peer, _)) = listener.accept().await {
                let mut text = String::new();
                if (&mut peer)
                    .take(8193)
                    .read_to_string(&mut text)
                    .await
                    .is_err()
                    || text.len() > 8192
                {
                    continue;
                }
                let reply = prompt_reply(&text, password.as_deref(), approved.as_deref(), &record);
                let _ = peer.write_all(reply.as_bytes()).await;
            }
        });
        Ok(Self {
            dir,
            socket,
            helper,
            pending,
            worker,
        })
    }
}
impl Drop for Prompts {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
