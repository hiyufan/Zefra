set -eu
action=$1
option=$2
template=$3
unit=zefra-panel.service
unitdir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
file="$unitdir/$unit"
data="$HOME/.local/share/zefra"
exe="$data/bin/zefra"

ctl() { systemctl --user "$@"; }
manager() { ctl show --property=Version >/dev/null 2>&1; }
instructions() {
    printf '后台启动：%s start\n前台启动：%s serve\n' "$exe" "$exe"
}
access_info() {
    printf '浏览器打开 %s\n' "$1"
    forwarding "${1##*:}"
}
forwarding() {
    port=$1
    dest="$(id -un)@服务器SSH地址"
    ssh_port=22
    if [ -n "${SSH_CONNECTION:-}" ]; then
        # OpenSSH supplies client IP/port and server IP/port, in that order.
        set -f
        set -- $SSH_CONNECTION
        if [ "$#" -eq 4 ]; then dest="$(id -un)@$3"; ssh_port=$4; fi
    fi
    printf '远程 VPS：在自己的电脑运行 ssh -NT -p %s -L %s:127.0.0.1:%s %s\n' "$ssh_port" "$port" "$port" "$dest"
}
require_manager() {
    manager || { echo '当前会话无法连接 systemd 用户服务。' >&2; instructions >&2; return 1; }
}
# Never operate on a different service which happens to use the same unit name.
check_unit() {
    if [ -e "$file" ] || [ -L "$file" ]; then
        if [ ! -f "$file" ] || [ -L "$file" ] || [ "$(cat "$file")" != "$(printf '%s' "$template")" ]; then
            echo "已有不同内容的服务文件：$file" >&2
            return 1
        fi
    fi
    fragment=$(ctl show --property=FragmentPath --value "$unit" 2>/dev/null || :)
    if [ -n "$fragment" ] && [ "$fragment" != "$file" ]; then
        echo "同名服务由其他位置管理：$fragment" >&2
        return 1
    fi
}
create_unit() {
    mkdir -p "$unitdir"
    candidate=$(mktemp "$unitdir/.zefra-panel-XXXXXXXX")
    trap 'rm -f "$candidate"' EXIT
    printf '%s' "$template" > "$candidate"
    ln "$candidate" "$file"
}
running() { ctl is-active --quiet "$unit"; }
status() {
    if [ -x "$exe" ]; then
        printf '已安装：%s · %s\n' "$("$exe" --version)" "$exe"
    else
        echo '面板尚未安装。请运行 zefra install。'
    fi
    if ! manager; then echo '当前会话没有可用的 systemd 用户管理器。'; return; fi
    check_unit
    if [ ! -e "$file" ]; then echo '尚未配置面板后台服务。'; return; fi
    state=$(ctl show --property=ActiveState --value "$unit")
    printf '面板服务：%s\n' "$state"
    if [ "$state" = active ]; then
        ctl show --property=StatusText --value "$unit"
    fi
}
# A user unit has its own environment. A foreground instance inherits the calling shell.
shell_config() {
    [ -n "${ZEFRA_WORKSPACE_TOKEN:-}${ZEFRA_SSH_CONTROL_TOKEN:-}${ZEFRA_UPDATE_TOKEN:-}${ZEFRA_DB_PATH:-}${ZEFRA_HTTPS_CATALOG:-}${ZEFRA_AGENT_DIR:-}${ZEFRA_SUBSCRIPTION_HOST:-}" ]
}
start_panel() {
    [ -x "$exe" ] || { echo '请先运行 zefra install。' >&2; return 1; }
    require_manager
    check_unit
    if shell_config; then
        echo '当前终端设置了 Zefra 环境变量。请使用 zefra serve 继承这些设置，或在用户服务中配置后从普通终端启动。' >&2
        return 1
    fi
    if [ ! -e "$file" ]; then create_unit; fi
    ctl daemon-reload
    if ! ctl "$1" "$unit"; then
        ctl stop "$unit" || :
        echo '面板启动失败。运行 zefra logs 检查端口占用或数据库错误。' >&2
        return 1
    fi
    info=$(ctl show --property=StatusText --value "$unit")
    url=${info%% *}
    case "$url" in http://127.0.0.1:*) ;; *) echo '面板未返回监听地址，请查看 zefra logs。' >&2; return 1;; esac
    ctl enable "$unit"
    printf '网页面板已就绪。%s\n' "$info"
    access_info "$url"
    if [ "$(loginctl show-user "$(id -u)" -p Linger --value 2>/dev/null || :)" != yes ]; then
        echo '需要退出登录后持续运行或开机即启动时，请为此账号启用 loginctl enable-linger。'
    fi
}
welcome() {
    if manager && ! shell_config; then
        operation=start
        check_unit
        if running; then
            operation=restart
            printf '重启后台面板以加载已安装的版本？[Y/n] ' >&2
        else
            printf '启动网页面板并启用 systemd 用户服务？[Y/n] ' >&2
        fi
        IFS= read -r answer || return 1
        case "$answer" in ''|y|Y) start_panel "$operation";; *) instructions;; esac
    else
        printf '使用当前终端在前台运行网页面板？[Y/n] ' >&2
        IFS= read -r answer || return 1
        case "$answer" in
            ''|y|Y) echo '前台运行，按 Ctrl+C 停止。'; forwarding 8787; exec "$exe" serve;;
            *) instructions;;
        esac
    fi
}
uninstall() {
    shared=false
    # Node services use the same executable, including during recovery.
    if [ -d "$data/services" ]; then shared=true; fi
    printf '将移除面板服务 %s。\n' "$unit"
    if "$shared"; then echo '本机保存有节点发布记录，将保留共用的 Zefra 程序。'
    else printf '将移除 %s 和它的更新备份。\n' "$exe"; fi
    echo '保留 SQLite 工作区、代理内核及节点配置。'
    if [ "$option" != --yes ]; then
        [ -t 0 ] || { echo '无人值守卸载请显式使用 zefra uninstall --yes。' >&2; return 1; }
        printf '确认卸载？[y/N] ' >&2
        IFS= read -r answer || return 1
        case "$answer" in y|Y) ;; *) echo '已取消。'; return;; esac
    fi
    if [ -e "$file" ] || [ -L "$file" ]; then
        require_manager
        check_unit
        ctl disable --now "$unit"
        rm -- "$file"
        ctl daemon-reload
    fi
    if ! "$shared"; then rm -f -- "$exe" "$exe.previous"; fi
    echo '面板已卸载。通过 npm 安装的 CLI 可用 npm uninstall -g zefra 移除（GitHub Packages 使用 @hiyufan/zefra）。'
}
case "$action" in
    instructions) instructions;;
    welcome) welcome;;
    menu)
        status
        if manager && running; then
            echo '管理服务：zefra stop | restart | status | logs'
            info=$(ctl show --property=StatusText --value "$unit")
            access_info "${info%% *}"
        else welcome; fi;;
    start|restart) start_panel "$action";;
    status) status;;
    stop)
        require_manager
        check_unit
        if [ -e "$file" ]; then ctl stop "$unit"; echo '面板后台服务已停止。'
        else echo '尚未配置面板后台服务。'; fi;;
    logs) require_manager; check_unit; exec journalctl --user -u "$unit" -n 60 --no-pager;;
    uninstall) uninstall;;
esac
