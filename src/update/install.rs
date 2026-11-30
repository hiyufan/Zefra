use super::release::{self, Package};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    fs::File,
    io::{self, Seek},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const RESTART_MARKER: &str = "ZEFRA_RESTART_FROM_UPDATE";

fn backup(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(".previous");
    name.into()
}

pub(super) fn stage(package: &Package) -> Result<PathBuf, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let parent = exe.parent().ok_or("无法确定面板安装目录")?;
    let active = File::open("/proc/self/exe").map_err(|e| e.to_string())?;
    active.try_lock().map_err(|_| "其他面板进程正在更新")?;
    let running = active.metadata().map_err(|e| e.to_string())?;
    let on_disk =
        fs::metadata(&exe).map_err(|_| "找不到正在运行的面板文件，请从安装路径重新启动")?;
    if (running.dev(), running.ino()) != (on_disk.dev(), on_disk.ino()) {
        return Err("磁盘上的面板已变更，请先重新启动".into());
    }
    let dir = tempfile::Builder::new()
        .prefix(".zefra-update-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .map_err(|e| format!("面板安装目录不可写：{e}"))?;
    let candidate = dir.path().join("zefra");
    {
        let mut file = File::options()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&candidate)
            .map_err(|e| e.to_string())?;
        if !release::download(&package.url, &file, package.size)? {
            return Err("发布包已不存在，请重新检查更新".into());
        }
        file.rewind().map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let size = io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
        if size != package.size || format!("{:x}", hash.finalize()) != package.digest {
            return Err("发布包大小或 SHA-256 校验失败，已取消安装".into());
        }
        file.set_permissions(fs::Permissions::from_mode(running.mode() & 0o777))
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
    }
    let probe = Command::new("timeout")
        .arg("10")
        .arg(&candidate)
        .arg("--version")
        .env_remove("ZEFRA_UPDATE_TOKEN")
        .env_remove("ZEFRA_WORKSPACE_TOKEN")
        .env_remove("ZEFRA_SSH_CONTROL_TOKEN")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("无法试运行发布包：{e}"))?;
    if !probe.status.success() || probe.stdout != format!("zefra {}\n", package.version).as_bytes()
    {
        return Err("发布包未通过版本或架构检查，已取消安装".into());
    }
    let previous = dir.path().join("previous");
    let directory = File::open(parent).map_err(|e| e.to_string())?;
    fs::hard_link(&exe, &previous)
        .and_then(|()| fs::rename(previous, backup(&exe)))
        .and_then(|()| directory.sync_all())
        .and_then(|()| fs::rename(&candidate, &exe))
        .map_err(|e| format!("无法替换面板程序：{e}"))?;
    if let Err(e) = directory.sync_all() {
        fs::rename(backup(&exe), &exe).map_err(|r| format!("写盘失败：{e}；还原失败：{r}"))?;
        return Err(format!("写盘失败，已还原旧版：{e}"));
    }
    Ok(exe)
}

fn restore_and_run(exe: &Path, args: &[String]) -> Result<(), String> {
    fs::rename(backup(exe), exe).map_err(|e| format!("还原旧版失败：{e}"))?;
    Err(Command::new(exe)
        .args(args)
        .env_remove(RESTART_MARKER)
        .exec()
        .to_string())
}

pub(super) fn restart(exe: &Path, port: u16) -> Result<(), String> {
    // After rename /proc/self/exe points at the old inode; the caller retains the install path.
    let mut args: Vec<_> = env::args().skip(1).collect();
    if args.get(1).is_some_and(|p| p == "0") {
        args[1] = port.to_string();
    }
    let err = Command::new(exe)
        .args(&args)
        .env(RESTART_MARKER, "1")
        .exec();
    eprintln!("启动新版失败：{err}");
    restore_and_run(exe, &args)
}

pub(crate) fn recover_startup(args: &[String], error: String) -> Result<(), String> {
    if env::var(RESTART_MARKER).as_deref() == Ok("1") && args.first().is_some_and(|a| a == "serve")
    {
        eprintln!("新版面板启动失败，正在还原：{error}");
        restore_and_run(&env::current_exe().map_err(|e| e.to_string())?, args)
    } else {
        Err(error)
    }
}
