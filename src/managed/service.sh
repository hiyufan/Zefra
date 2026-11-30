set -eu
umask 077
action=$1
key=$2
id=$3
bin="$HOME/.local/share/zefra/bin"
export PATH="$bin:$PATH"
root="$HOME/.local/share/zefra/services/$key"
unit="zefra-node-$key.service"
unitdir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
dir="$root/$id"
mkdir -p "$root"
active() { if [ -L "$root/current" ]; then readlink "$root/current"; else echo none; fi; }
switch_to() {
    ln -s "$1" "$root/.next-$$"
    mv -Tf "$root/.next-$$" "$root/current"
}
if [ "$action" = run ]; then
    dir="$root/$(active)"
    core=$(cat "$dir/core")
    exe=$(cat "$dir/exe")
    case "$core" in
        xray) exec "$exe" run -c "$dir/config.json";;
        sing-box) exec "$exe" run -c "$dir/config.json";;
        shoes) exec "$exe" -t 1 "$dir/config.yaml";;
    esac
    exit 1
fi
exec 9>"$root/lock"
flock -w 10 9
current=$(active)
case "$action" in
    stage)
        core=$4
        exe=$(command -v "$core") || { echo "请先安装 $core" >&2; exit 1; }
        systemctl --user show --property=Version >/dev/null
        test -x "$bin/zefra"
        temp=$(mktemp -d "$root/.stage-XXXXXXXX")
        trap 'rm -rf "$temp"' EXIT
        printf '%s\n' "$current" >"$temp/previous"
        printf '%s\n' "$exe" >"$temp/exe"
        printf '%s\n' "$core" >"$temp/core"
        case "$core" in
            xray) cat >"$temp/config.json"; "$exe" run -test -c "$temp/config.json" >&2;;
            sing-box) cat >"$temp/config.json"; "$exe" check -c "$temp/config.json" >&2;;
            shoes) cat >"$temp/config.yaml"; "$exe" check "$temp/config.yaml" >&2;;
        esac
        mv -T "$temp" "$dir"
        echo "$current";;
    activate)
        test "$(cat "$dir/previous")" = "$current" || { echo '预检后活动版本发生变化' >&2; exit 1; }
        mkdir -p "$unitdir"
        candidate=$(mktemp "$unitdir/.zefra-XXXXXXXX")
        trap 'rm -f "$candidate"' EXIT
        cat > "$candidate" <<EOF
[Unit]
Description=Zefra managed proxy $key
[Service]
ExecStart="%h/.local/share/zefra/bin/zefra" run-managed $key
Restart=on-failure
RestartSec=2
[Install]
WantedBy=default.target
EOF
        if [ -e "$unitdir/$unit" ]; then
            [ "$(sha256sum <"$candidate")" = "$(sha256sum <"$unitdir/$unit")" ] || { echo "已有同名服务，内容不匹配" >&2; exit 1; }
        else
            ln "$candidate" "$unitdir/$unit"
        fi
        systemctl --user daemon-reload
        switch_to "$id"
        systemctl --user enable "$unit" >&2
        systemctl --user restart "$unit"
        systemctl --user is-active --quiet "$unit"
        echo "$id";;
    running)
        test "$current" = "$id"
        systemctl --user is-active --quiet "$unit"
        pid=$(systemctl --user show --property=MainPID --value "$unit")
        test "$pid" -gt 0
        tr '\000' '\n' < "/proc/$pid/cmdline" | grep -Fx -- "$dir/config.$4" >/dev/null
        ;;
    rollback)
        previous=$(cat "$dir/previous")
        # A different, newer generation belongs to another publish.
        if [ "$current" != "$id" ] && [ "$current" != "$previous" ]; then
            echo "活动版本已变化：$current" >&2; exit 1
        fi
        if [ "$current" = "$id" ] || [ -f "$dir/restoring" ]; then
            touch "$dir/restoring"
            if [ "$previous" = none ]; then
                systemctl --user disable --now "$unit" >&2
                rm -f "$root/current"
            else
                switch_to "$previous"
                systemctl --user restart "$unit"
                systemctl --user is-active --quiet "$unit"
            fi
            rm -f "$dir/restoring"
        fi
        echo "$previous";;
esac
