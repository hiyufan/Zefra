# Zefra

用 SSH 接入 Linux 机器，在一个面板里编排和验证 Shoes、sing-box、Xray 多跳线路。

安装包自带 Linux x86_64 和 aarch64 二进制。装好后运行 `zefra --version` 检查版本，运行 `zefra install` 安装面板和默认内核 Shoes。只装面板可用 `zefra install --cores none`。

```sh
~/.local/share/zefra/bin/zefra serve
```

浏览器打开 http://127.0.0.1:8787。[项目首页和使用手册](https://github.com/hiyufan/Zefra#readme)
