use semver::Version;
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Seek},
    process::{Command, Stdio},
};

const LATEST: &str = "https://api.github.com/repos/hiyufan/Zefra/releases/latest";
const DOWNLOADS: &str = "https://github.com/hiyufan/Zefra/releases/download";
const MAX_BINARY: u64 = 48 * 1024 * 1024;

#[derive(Deserialize)]
pub(super) struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

pub(super) struct Package {
    pub version: Version,
    pub size: u64,
    pub digest: String,
    pub url: String,
}

pub(super) fn installed() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version")
}

pub(super) fn latest() -> Result<Option<Release>, String> {
    let mut file = tempfile::tempfile().map_err(|e| e.to_string())?;
    if !download(LATEST, &file, 1024 * 1024)? {
        return Ok(None);
    }
    file.rewind().map_err(|e| e.to_string())?;
    let release: Release = serde_json::from_reader(file.take(1024 * 1024))
        .map_err(|_| "无法解析 GitHub Release 信息")?;
    Ok(Some(release))
}

impl Release {
    pub(super) fn package(self, arch: &str) -> Result<Option<Package>, String> {
        let version = self
            .tag_name
            .strip_prefix('v')
            .and_then(|tag| Version::parse(tag).ok())
            .ok_or("发布标签需要是 v主版本.次版本.补丁版本")?;
        if self.draft || self.prerelease || !version.pre.is_empty() || !version.build.is_empty() {
            return Err("该发布不是稳定版本".into());
        }
        if version <= installed() {
            return Ok(None);
        }
        let name = format!("zefra-linux-{arch}");
        let asset = self
            .assets
            .into_iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("该版本缺少 {name} 发布包"))?;
        let digest = asset
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("发布包缺少有效的 SHA-256 摘要")?;
        if !(1..=MAX_BINARY).contains(&asset.size) {
            return Err("发布包大小超出限制".into());
        }
        Ok(Some(Package {
            url: format!("{DOWNLOADS}/v{version}/{name}"),
            version,
            size: asset.size,
            digest: digest.to_ascii_lowercase(),
        }))
    }
}

// Only fixed repository URLs reach curl. The output file is separate from the HTTP status.
pub(super) fn download(url: &str, file: &File, limit: u64) -> Result<bool, String> {
    let output = Command::new("curl")
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--max-filesize",
            &limit.to_string(),
            "--user-agent",
            "Zefra-Updater",
            "--write-out",
            "%{stderr}%{http_code}",
            url,
        ])
        .env_remove("ZEFRA_UPDATE_TOKEN")
        .env_remove("ZEFRA_WORKSPACE_TOKEN")
        .env_remove("ZEFRA_SSH_CONTROL_TOKEN")
        .stdin(Stdio::null())
        .stdout(file.try_clone().map_err(|e| e.to_string())?)
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|p| p.wait_with_output())
        .map_err(|e| format!("无法运行 curl：{e}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() == Some(22) && stderr.ends_with("404") {
        return Ok(false);
    }
    if !output.status.success() || !stderr.ends_with("200") {
        return Err("GitHub 下载失败，请检查网络、API 限额和发布包状态".into());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Release {
        Release {
            tag_name: format!("v{}.0.0", installed().major + 1),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: "zefra-linux-aarch64".into(),
                size: 1024,
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
            }],
        }
    }

    #[test]
    fn require_a_newer_stable_version_and_verified_architecture_asset() {
        assert!(fixture().package("aarch64").unwrap().is_some());
        assert!(fixture().package("x86_64").is_err());
        let mut release = fixture();
        release.tag_name = format!("v{}", installed());
        assert!(release.package("aarch64").unwrap().is_none());
        let mut release = fixture();
        release.tag_name.push_str("-rc.1");
        assert!(release.package("aarch64").is_err());
        let mut release = fixture();
        release.assets[0].digest = None;
        assert!(release.package("aarch64").is_err());
        let mut release = fixture();
        release.assets[0].size = MAX_BINARY + 1;
        assert!(release.package("aarch64").is_err());
    }
}
