set -eu
umask 077
mode=$1
selection=$2
source_exe=$3
dir="$HOME/.local/share/zefra/bin"
mkdir -p "$dir"
if [ "$mode" = panel ] && [ "$selection" = default ]; then
    selection=shoes
    if [ -t 0 ]; then
        printf '选装内核 [shoes]（可填 xray、sing-box、逗号分隔多个，或 none）：' >&2
        IFS= read -r choice
        selection=${choice:-shoes}
    fi
fi
case "$selection" in ''|,*|*,|*,,*) echo '无效的内核列表' >&2; exit 1;; esac
tmp=$(mktemp -d "$dir/.setup-XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
# Only fixed archives and their verified executables enter the private bin directory.
install_core() {
    core=$1
    arch=$(uname -m)
    case "$core/$arch" in
        xray/x86_64) archive=Xray-linux-64.zip; sha=b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82;;
        xray/aarch64) archive=Xray-linux-arm64-v8a.zip; sha=64ed6858982a7f5eb85d88b811089063bd4f17561f4c8f44e0f1dc8e6f6430be;;
        sing-box/x86_64) archive=sing-box-1.14.6-linux-amd64.tar.gz; sha=273e16c1c7881bee94d71e2e38f5bbb5e14971995fd8dd4e145394bf6d23311b;;
        sing-box/aarch64) archive=sing-box-1.14.6-linux-arm64.tar.gz; sha=7c38264607307de3d2d715f231833b329d84720da4cfd820400ff7ec7ca0d5ea;;
        shoes/x86_64) archive=shoes-x86_64-unknown-linux-musl.tar.gz; sha=83a31e39a622b0a28d74b8c73488bb8aa42b1758251b355685f65c80f484e5a6;;
        shoes/aarch64) archive=shoes-aarch64-unknown-linux-musl.tar.gz; sha=e394e1f447102935a286ab8616970f762a9cd53ee816033e0e151cb7788aca55;;
        *) echo "不支持的内核或架构：$core / $arch" >&2; return 1;;
    esac
    case "$core" in
        xray) release=XTLS/Xray-core/releases/download/v26.11.9; version=version;;
        sing-box) release=SagerNet/sing-box/releases/download/v1.14.6; version=version;;
        shoes) release=cfal/shoes/releases/download/v0.3.8; version=--version;;
    esac
    if [ -x "$dir/$core" ] && [ -f "$dir/.$core.sha256" ]; then
        if read -r archive_sha binary_sha < "$dir/.$core.sha256" &&
            [ "$archive_sha" = "$sha" ] && printf '%s  %s\n' "$binary_sha" "$dir/$core" | sha256sum --check --status; then
            return 0
        fi
    fi
    curl --disable --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
        --max-time 65 --max-filesize 67108864 --output "$tmp/archive" "https://github.com/$release/$archive"
    printf '%s  %s\n' "$sha" "$tmp/archive" | sha256sum --check --status
    if [ "$core" = xray ]; then
        unzip -p "$tmp/archive" xray > "$tmp/$core"
    else
        tar -tzf "$tmp/archive" > "$tmp/members"
        member=$(awk -F/ -v core="$core" '$NF==core {print}' "$tmp/members")
        test -n "$member"
        tar -xOzf "$tmp/archive" -- "$member" > "$tmp/$core"
    fi
    chmod 700 "$tmp/$core"
    "$tmp/$core" "$version" >&2
    binary_sha=$(sha256sum <"$tmp/$core")
    printf '%s %s\n' "$sha" "${binary_sha%% *}" > "$tmp/.$core.sha256"
}
if [ "$selection" != none ]; then
    IFS=,
    set -f
    set -- $selection
    unset IFS
    for core do install_core "$core"; done
    for core do
        if [ -f "$tmp/$core" ]; then mv -fT "$tmp/$core" "$dir/$core"; mv -fT "$tmp/.$core.sha256" "$dir/.$core.sha256"; fi
    done
fi
if [ "$mode" = panel ]; then
    if ! [ "$source_exe" -ef "$dir/zefra" ]; then
        install -m 700 "$source_exe" "$tmp/zefra"
        mv -fT "$tmp/zefra" "$dir/zefra"
    fi
    printf '启动面板：%s/zefra serve\n' "$dir"
fi
