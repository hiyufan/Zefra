# Zefra

用 SSH 接入 Linux 机器，在一个面板里编排和验证 Shoes、sing-box、Xray 多跳线路。

安装包自带 Linux x86_64 和 aarch64 二进制。安装后在终端运行：

```sh
zefra
```

首次运行时按回车选用 Shoes，然后按提示启动网页面板。在提供 systemd 用户服务的 VPS 上，面板可以在后台运行。再次运行 `zefra` 查看状态和地址，或用 `zefra logs` 查看日志。只装面板可运行 `zefra install --cores none`。

浏览器打开 http://127.0.0.1:8787。[项目首页和使用手册](https://github.com/hiyufan/Zefra#readme)
