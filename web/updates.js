const version = async () => {
  const response = await fetch("/panel/version", { cache: "no-store" });
  if (!response.ok) throw new Error("无法读取面板版本，在线更新需要 Linux 控制机。");
  return response.json();
};

export async function openUpdates() {
  const section = document.getElementById("panel-updates");
  const installed = document.getElementById("installed-version");
  const check = document.getElementById("check-update");
  const form = document.getElementById("apply-update");
  const status = document.getElementById("update-status");
  const token = document.getElementById("update-token");
  let candidate;

  section.hidden = false;
  check.disabled = true;
  const local = await version();
  installed.textContent = local.version;
  check.disabled = false;

  check.onclick = async () => {
    check.disabled = true;
    form.hidden = true;
    token.value = "";
    status.textContent = "正在检查稳定版…";
    try {
      const response = await fetch("/panel/update/check", { method: "POST" });
      if (!response.ok) throw new Error(await response.text());
      const result = await response.json();
      if (result.status === "available") {
        candidate = result.version;
        status.textContent = `可更新到 v${candidate} · ${(result.size / 1048576).toFixed(1)} MiB。`;
        form.hidden = !local.enabled;
        if (!local.enabled) status.textContent += " 在控制机设置 ZEFRA_UPDATE_TOKEN 并重新启动面板后可安装。";
      } else {
        status.textContent = result.status === "current" ? "当前已是最新稳定版或更高版本。" : "尚无可公开读取的稳定版 Release。";
      }
    } catch (error) {
      status.textContent = error.message;
    } finally {
      check.disabled = false;
    }
  };

  form.onsubmit = async event => {
    event.preventDefault();
    check.disabled = form.inert = true;
    status.textContent = "正在下载并校验发布包…";
    try {
      const headers = { "Content-Type": "application/json", Authorization: "Bearer " + token.value };
      token.value = "";
      const response = await fetch("/panel/update/apply", {
        method: "POST", headers, body: JSON.stringify({ version: candidate }),
      });
      if (!response.ok) throw new Error(await response.text());
      form.hidden = true;
      status.textContent = "已安装，正在等待新版面板启动…";
      for (let attempt = 0; attempt < 30; attempt++) {
        await new Promise(resolve => setTimeout(resolve, 1000));
        const active = await version().catch(() => null);
        if (active?.version === candidate) {
          installed.textContent = candidate;
          status.textContent = "面板已更新至 v" + candidate + "。";
          return;
        }
      }
      status.textContent = "尚未确认新版启动。请刷新查看当前版本，或检查控制机日志。";
    } catch (error) {
      status.textContent = error.message;
    } finally {
      check.disabled = form.inert = false;
    }
  };
}
