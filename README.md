# Zefra

一台 VPS 做入口，另一台做落地。用 Zefra 把两台机器通过 SSH 接进面板，选好顺序，就能从入口发出一次代理请求，验证流量确实到了落地机。需要多一跳时，把中转节点加在两者之间即可。

默认内核是 **Shoes**。同一条线路可以混用 **sing-box** 和 **Xray**。面板和节点工具共用一个 Rust 二进制，控制机用内置 SQLite 保存工作区。

[安装](#安装) · [配第一条线路](#配第一条线路) · [使用手册](docs/guide.md) · [开发与发布](docs/development.md)

![Zefra 多机链路页中的三跳线路，流量从 entry 经 relay 到 exit](docs/images/workbench.png)

## 安装

Linux x86_64 和 aarch64 可以直接使用 [GitHub Release](https://github.com/hiyufan/Zefra/releases) 里的独立二进制，或安装同一版本的 npm 包。npm 包内置两种架构的程序。

| 渠道 | 命令 |
| --- | --- |
| npmjs | `npm install -g zefra` |
| GitHub Packages | 将 `@hiyufan` 指向 `https://npm.pkg.github.com` 并登录后，运行 `npm install -g @hiyufan/zefra` |
| GitHub Release 的 npm 安装包 | `npm install -g https://github.com/hiyufan/Zefra/releases/download/v0.1.1/zefra-0.1.1.tgz` |

安装后，在终端运行 `zefra` 开始首次配置。按回车选用 Shoes，再按回车启动网页面板。有 systemd 用户管理器时，引导会启用后台服务；其他环境可以前台运行。首页通过启动检查后，终端会显示访问地址。

要从源码构建，在项目目录中用当前稳定版 Rust 运行以下命令。

```sh
cargo build --release --locked
./target/release/zefra
```

浏览器打开 **http://127.0.0.1:8787**。面板装在远端 VPS 时，可从自己的电脑建立 SSH 转发，再打开同一地址。

```sh
ssh -NT -L 8787:127.0.0.1:8787 user@your-vps
```

安装器支持 Linux x86_64 和 aarch64，以当前用户身份运行。下载内核需要 curl、sha256sum 和 tar，选择 Xray 还需要 unzip。在只运行面板的机器上可以跳过内核，也可以一次安装多个。

| 安装内容 | 命令 |
| --- | --- |
| 面板和 Shoes，无人值守 | `./target/release/zefra install --cores shoes` |
| 仅面板 | `./target/release/zefra install --cores none` |
| 面板和多个内核 | `./target/release/zefra install --cores shoes,sing-box,xray` |

再次运行 `zefra` 可查看后台状态和访问地址。用 `zefra status` 核对正在运行的版本和数据库位置，用 `zefra logs` 排查启动失败。从旧版升级时，先运行 `npm install -g zefra@latest`（GitHub Packages 使用 `@hiyufan/zefra@latest`），再运行 `zefra install` 更新用户目录中的面板。更多命令见[管理面板服务](docs/guide.md#管理面板服务)。

## 配第一条线路

1. 首页选择 **接入第一台机器**，填写 SSH 地址。保存后，在节点清单点 **SSH 接入机器** 添加第二台。首次接入时，对照 VPS 控制台核对主机指纹，然后选择要安装的内核。
2. 在 **多机链路 → 新建链路** 依次选择入口和落地，填写各自的监听地址和 TCP 端口。落地地址要能从入口机访问。想先看一条完整线路，可以导入仓库里的 [三跳示例](examples/chain.yaml)。
3. 预演并保存清单，在 **发布与恢复** 核对每一跳应放行的端口和来源，然后点 **发布并验证**。Zefra 先用各内核检查配置，再从落地向入口逐台切换。验证失败会尝试恢复上一版。
4. 在 **客户端订阅** 选入口，填写客户端能访问的地址，下载 Mihomo、sing-box 或 Shadowrocket 配置。

当前支持无认证的 SOCKS5 和 HTTP CONNECT。请在受控网络或加密隧道内连接各跳，按来源限制主机防火墙和云安全组。面板会提示需要的端口。发布验证从入口机发起，客户端到入口这一段要从客户端所在网络测试。SSH 发布需要目标机有可用的 systemd 用户服务和 flock，入口机还需要 curl。

## 日常使用

| 想做什么 | 从哪里开始 |
| --- | --- |
| 修改一个入站走哪个上游 | 分别在「入站」「出站」「路由」编辑，保存前可以对照受影响的线路和内核配置。[中转配置示例](docs/guide.md#配一条中转线路) |
| 比较 HTTPS 入口、给客户端配置备用线路 | 在「客户端订阅」比较候选域名的 TLS 建连耗时，或导出带备用入口的客户端配置。[客户端与订阅](docs/guide.md#场景模板与客户端订阅) |
| 换控制机，或把配置纳入 Git | 用工作区备份保留 SSH 绑定和核对报告，用 YAML 保存节点和链路声明。[备份与迁移](docs/guide.md#工作区存储与备份) |
| 查看节点上次核对时的配置 | 打开「网络诊断 → 节点采集报告」查看采集时间、配置摘要和监听端口结果。[节点核对](docs/guide.md#在面板核对节点) |

也可以直接在命令行查看落地节点会得到的原生配置。在仓库根目录运行下面的命令。

```sh
./target/release/zefra render examples/chain.yaml exit
```
