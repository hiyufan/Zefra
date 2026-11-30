# 开发与发布

命令均从仓库根目录运行。面板的 HTML、CSS 和 JavaScript 直接编入 Rust 二进制。开发前端时，重新运行 `cargo run -- serve` 即可加载改动。

## 开发检查

Rust 使用 2024 版 rustfmt 样式。提交前运行与 CI 相同的检查：

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
node --test tests/*.test.mjs
```

运行 `cargo fmt --all` 可自动排版。Clippy 的阈值见 [clippy.toml](../clippy.toml)，包括函数 80 行、嵌套 5 层、认知复杂度 20。拆分时按职责划界，例如每种订阅格式有自己的渲染函数。SSH 诊断按原因分类后再生成界面文案。节点编辑规则可直接用 Node 测试，页面负责表单和保存。

CI 另设 Linux 集成任务，构建 release 后验证面板访问、SQLite 的并发保存和重启恢复、SSH 接入以及面板在线更新。三个代理内核的转发验证见下方「已验证的范围」。

## 发布可更新的版本

1. 更新 `Cargo.toml` 的包版本（例如 `0.1.1`），运行 `cargo check` 更新 `Cargo.lock`，通过检查后一起提交。
2. 向 GitHub 推送对应稳定标签（例如 `v0.1.1`）。[发布工作流](../.github/workflows/release.yml) 在 x86_64 和 ARM64 的 Linux runner 上构建 musl 二进制，并检查程序报告的版本与标签一致。
3. 工作流用两个构建产物打包并离线试装两份 npm 安装包，将两个二进制和两份 tarball 上传到同一草稿 Release 后发布。当仓库和稳定 Release 可公开读取时，已安装的面板即可检查到新版本。

### 两个 npm 注册表

GitHub Packages 使用 `@hiyufan/zefra`，由发布任务的 `GITHUB_TOKEN` 上传。在客户端运行 `npm config set @hiyufan:registry https://npm.pkg.github.com --location=user` 并使用有读取权限的账号登录该注册表。随后可用 `npm install -g @hiyufan/zefra` 安装。

npmjs 使用 `zefra`。首次由维护者登录 npm，下载该次 GitHub Release 的 `zefra-<版本>.tgz`，运行 `npm publish ./zefra-<版本>.tgz --registry=https://registry.npmjs.org --access public`，并完成 npm 的账号验证。之后，在包设置的 **Trusted Publisher** 中指定 GitHub 用户 `hiyufan`、仓库 `Zefra`、工作流 `release.yml`，允许直接发布。后续标签使用 GitHub Actions 的 OIDC 授权。同版本重跑会核对注册表和 Release 中 tarball 的完整性摘要。[npm Trusted Publishing](https://docs.npmjs.com/trusted-publishers/)

## 模块边界

| 位置 | 输入与输出 |
| --- | --- |
| `web/index.html`、`web/app.js` | 面板导航、当前清单和节点浏览。 |
| `web/editor.js` | 管理节点基本信息、预览和下载节点配置。 |
| `web/network.js` | 本节点的入站、出站和路由管理，以及引用的同步修改。 |
| `src/model.rs` | 定义版本、节点和入站协议，校验节点名称、端口范围和同节点端口冲突。 |
| `src/drivers/` | 将已校验的入站转换为原生配置和建议文件名。每种内核负责自己的字段映射。 |
| `src/managed/` | 安装选定内核，在目标节点切换服务版本并验证链路。 |
| `src/storage/` | 工作区读写、版本冲突检查和 SQLite 表结构升级入口。 |
| `src/main.rs` | HTTP 和命令行入口、按名称选择节点。 |
| `src/deployment.rs` | 候选配置校验、原子写入和采集本机报告。 |
| `src/review.rs`、`web/app.js` | 将节点报告与清单按节点名配对，比较磁盘配置和期望摘要。 |

例如扩展现有 HTTP 入站的 Shoes 字段映射，只需定位 `src/drivers/shoes.rs`。新增 TLS 或分流能力时，应先定义共享语义，再由各驱动声明能力并为不支持的组合返回错误。订阅输出属于客户端配置，适合独立于服务端驱动实现。

## 已验证的范围

- 在 Linux x86-64 上用 Xray 26.11.9、sing-box 1.14.6、Shoes 0.3.8 的原生工具检查生成的配置，并逐个启动内核，通过两个入站请求本地 HTTP 服务。回归测试还覆盖端口占用、无效声明保留已有配置。
- 在 PATH 中准备三个内核和 curl 后，执行 `cargo build --release --locked` 和 `python3 -m unittest discover -s tests -p '*smoke.py'` 可复现。中转测试分别关闭两个上游，核对受影响的入站，并确认未匹配的入站仍能直连。
- 初版 Linux x86-64 release 构建的可执行文件约 1.57 MiB。在 128 MiB 进程虚拟地址空间限制下，控制面以 8 并发完成 240 次单节点预览，空闲 RSS 为 3.25 MiB，峰值 RSS 为 3.59 MiB。测量对象是 Zefra 进程，整机还需计入系统、内核和连接负载。

- 接入 SQLite 后，在 Linux x86-64 的本地 release 构建上写入并读回三节点示例（无 SSH 绑定和报告），二进制为 5.05 MiB，数据库文件为 8 KiB，当时面板进程 RSS 约 7.2 MiB。此数值只对应这次空闲读数。

## 下一阶段

跨机发布的后续验收包括真实多台 VPS、用户服务跨重启驻留，以及混合内核发布时的断网恢复。随后扩展按目标地址分流、服务端 TLS 证书管理和按内核能力展示的分流、端口复用选项。晚高峰场景的收益需要用指定线路的同时段延迟、丢包和吞吐对照测量。128/256 MiB 整机部署需在包含代理内核和实际连接负载的环境中独立验收。

驱动格式参考 [Xray 文档](https://xtls.github.io/config/)、[sing-box 文档](https://sing-box.sagernet.org/configuration/) 和 [Shoes 官方示例](https://github.com/cfal/shoes/tree/v0.3.8/examples)。

## 实现参考

- 3X-UI 的心跳结构分别记录面板连通性、内核状态和错误。Zefra 的核对表也把来源和采集时间放在状态旁边。[3X-UI 节点服务](https://github.com/MHSanaei/3x-ui/blob/15feed9ea7474b9fde779c219b888cbd70e4707e/internal/web/service/node.go#L34-L55)
- Remnawave Node 在判断是否重启前检查内核运行情况和配置哈希。Zefra 将相同内容的重复部署处理为 `unchanged`，可供外部部署流程决定是否重载。[Remnawave Node 启动逻辑](https://github.com/remnawave/node/blob/52d0f1c00c23bf99912687cb3b75faffb2d3bffb/src/modules/xray-core/xray.service.ts#L152-L179)
- Marzban 会对已连接节点查询内核统计，调用失败时触发恢复。Zefra 现阶段采集 TCP 端口探测，链路发布时另有端到端验证。[Marzban 健康检查](https://github.com/Gozargah/Marzban/blob/7f396db3e703d71a28060bc9ce4a532ec64cb1f4/app/jobs/0_xray_core.py#L11-L31)
