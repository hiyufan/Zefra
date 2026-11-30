#[derive(Debug, PartialEq, Eq)]
pub(super) enum RemoteFailure {
    ChangedHostKey,
    LoginDenied,
    IncompatibleBinary,
    ChecksumMismatch,
    CoreInstall,
    UnverifiedHost,
    ConnectionRefused,
    ConnectionTimeout,
    UnknownHostname,
    Other,
}

impl RemoteFailure {
    pub(super) fn from_stderr(stderr: &[u8]) -> Self {
        let diagnostic = String::from_utf8_lossy(stderr);
        for (marker, failure) in [
            (
                "REMOTE HOST IDENTIFICATION HAS CHANGED",
                Self::ChangedHostKey,
            ),
            ("Permission denied (", Self::LoginDenied),
            ("ZEFRA_INCOMPATIBLE", Self::IncompatibleBinary),
            ("ZEFRA_CHECKSUM", Self::ChecksumMismatch),
            ("ZEFRA_CORE_INSTALL", Self::CoreInstall),
            ("Host key verification failed", Self::UnverifiedHost),
            ("Connection refused", Self::ConnectionRefused),
            ("Connection timed out", Self::ConnectionTimeout),
            ("Operation timed out", Self::ConnectionTimeout),
            ("Could not resolve hostname", Self::UnknownHostname),
        ] {
            if diagnostic.contains(marker) {
                return failure;
            }
        }
        Self::Other
    }

    pub(super) fn for_target(&self, host: &str, port: Option<u16>) -> String {
        if matches!(self, Self::ConnectionTimeout | Self::ConnectionRefused) {
            let port = port.map_or_else(
                || "SSH 配置使用的 TCP 端口".into(),
                |port| format!("TCP {port}"),
            );
            return format!(
                "{} 请在 {host} 的主机防火墙和云安全组核对 {port}，允许 SSH 连接的实际来源 IP。",
                self.message()
            );
        }
        self.message().into()
    }

    fn message(&self) -> &'static str {
        match self {
            Self::ChangedHostKey => "SSH 主机密钥已变化。请在面板主机核对 known_hosts 后重试。",
            Self::LoginDenied => "SSH 登录被拒绝，请检查用户、SSH Agent 或密码。",
            Self::IncompatibleBinary => "远端无法运行候选程序，请提供适配该系统的 Linux 构建。",
            Self::ChecksumMismatch => "上传文件的 SHA-256 不一致，请重新接入。",
            Self::CoreInstall => "内核安装失败，请检查目标机的下载连接、磁盘空间和解包工具后重试。",
            Self::UnverifiedHost => "SSH 主机身份校验失败。",
            Self::ConnectionRefused => {
                "目标 SSH 端口拒绝连接。请核对 SSH 服务是否启动、监听端口是否正确。"
            }
            Self::ConnectionTimeout => "SSH 连接超时。请核对目标地址、路由及入站规则。",
            Self::UnknownHostname => "面板主机无法解析 SSH 地址。",
            Self::Other => "SSH 操作失败，请核对连接、远端目录权限及节点工具的安装状态。",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RemoteFailure;

    #[test]
    fn connect_errors_describe_the_configured_port_without_guessing_an_alias_port() {
        for reason in [
            "Connection refused",
            "Connection timed out",
            "Operation timed out",
        ] {
            let failure = RemoteFailure::from_stderr(reason.as_bytes());
            assert!(failure.for_target("edge", Some(2222)).contains("TCP 2222"));
            assert!(
                failure
                    .for_target("edge", None)
                    .contains("SSH 配置使用的 TCP 端口")
            );
        }
        assert!(
            !RemoteFailure::LoginDenied
                .for_target("edge", Some(22))
                .contains("防火墙")
        );
    }

    #[test]
    fn host_key_change_takes_precedence_over_verification_failure() {
        let diagnostic = b"REMOTE HOST IDENTIFICATION HAS CHANGED\nHost key verification failed";
        assert_eq!(
            RemoteFailure::from_stderr(diagnostic),
            RemoteFailure::ChangedHostKey
        );
        assert_eq!(
            RemoteFailure::from_stderr(b"unrecognized remote output"),
            RemoteFailure::Other
        );
    }
}
