import { confirmPlan } from "./changes.js";

const schema = "zefra.workspace-backup/v1";
const $ = id => document.getElementById(id);

async function readSnapshot() {
  const response = await fetch("/workspace", {cache: "no-store"});
  if (!response.ok) throw new Error(await response.text() || "无法读取工作区");
  return response.json();
}

// SQLite materializes optional fields on read. Omit their defaults on the wire,
// so even a workspace saved near the request limit can be transferred.
function backupDocument(workspace) {
  const {edited, machines, reports, ...manifest} = workspace;
  const document = {...manifest, reports: reports.map(report => {
    if (report.disk_sha256 !== null) return report;
    const {disk_sha256, ...observation} = report;
    return observation;
  })};
  if (edited) document.edited = true;
  if (machines.length) {
    document.machines = machines.map(machine =>
      Object.fromEntries(Object.entries(machine).filter(([, value]) => value !== null)));
  }
  return document;
}

function sshTarget(binding) {
  if (!binding) return "无绑定";
  const host = binding.host.includes(":") ? "[" + binding.host + "]" : binding.host;
  const address = (binding.user ? binding.user + "@" : "") + host + (binding.port ? ":" + binding.port : "");
  const method = binding.auth === "key" ? "密钥" : "密码";
  return address + " · " + method + " · " + (binding.fingerprint || "无工作区指纹");
}

function restoreSummary(preview, candidate) {
  const section = document.createElement("section");
  section.className = "import-impact restore-bindings";
  const machines = candidate.machines ?? [];
  const summary = document.createElement("p");
  summary.textContent = `SSH 绑定 ${preview.current_machines.length} → ${machines.length}，部署报告 ${preview.current_reports} → ${candidate.reports.length}。`;
  section.append(summary);
  const before = new Map(preview.current_machines.map(binding => [binding.node, binding]));
  const after = new Map(machines.map(binding => [binding.node, binding]));
  for (const node of new Set([...before.keys(), ...after.keys()])) {
    const old = sshTarget(before.get(node));
    const next = sshTarget(after.get(node));
    if (old === next) continue;
    const title = document.createElement("strong");
    title.textContent = node + " · SSH 绑定变更";
    const bindings = document.createElement("dl");
    for (const [label, value] of [["当前", old], ["恢复后", next]]) {
      const term = document.createElement("dt");
      term.textContent = label;
      const data = document.createElement("dd");
      data.textContent = value;
      bindings.append(term, data);
    }
    section.append(title, bindings);
  }
  return section;
}

async function readBackup(file) {
  if (file.size > 1024 * 1024) throw new Error("备份文件超过 1 MiB。");
  let backup;
  try { backup = JSON.parse(await file.text()); }
  catch { throw new Error("无法读取备份 JSON，请选择从「备份与恢复」下载的文件。"); }
  if (backup?.schema !== schema || !backup.workspace) {
    throw new Error("不支持此备份格式，请选择 Zefra 工作区 v1 备份。YAML 清单可在节点清单中导入。");
  }
  return backup.workspace;
}

export async function openBackups({post, download, notify}) {
  const save = $("backup-download");
  const choose = $("backup-choose");
  const picker = $("backup-file");
  let snapshot = await readSnapshot();
  function showCurrent() {
    const workspace = snapshot.workspace;
    $("backup-current").textContent = workspace
      ? workspace.filename + " · 工作区版本 " + snapshot.revision + " · " + workspace.machines.length
        + " 个 SSH 绑定 · " + workspace.reports.length + " 份报告"
      : "数据库中还没有已保存的工作区，可从备份恢复。";
    save.disabled = !workspace;
    choose.disabled = false;
  }
  $("backups").hidden = false;
  showCurrent();
  save.onclick = async () => {
    save.disabled = choose.disabled = true;
    try {
      snapshot = await readSnapshot();
      if (!snapshot.workspace) throw new Error("没有可备份的工作区。");
      const backup = {schema, workspace: backupDocument(snapshot.workspace)};
      const date = new Date().toISOString().slice(0, 10);
      download("zefra-workspace-" + date + "-r" + snapshot.revision + ".json", JSON.stringify(backup));
      notify("已生成工作区备份。", false);
    } catch (error) { notify(error.message); }
    finally { showCurrent(); }
  };
  choose.onclick = () => picker.click();
  picker.onchange = async () => {
    const file = picker.files[0];
    if (!file) return;
    choose.disabled = save.disabled = true;
    notify("");
    try {
      const workspace = await readBackup(file);
      const preview = await (await post("/workspace/restore-preview", workspace)).json();
      const summary = restoreSummary(preview, workspace);
      if (!await confirmPlan(preview.nodes, file.name, "确认恢复工作区", summary)) return;
      const response = await post("/workspace", {revision: preview.revision, workspace});
      snapshot = {revision: await response.json(), workspace: {...workspace, machines: workspace.machines ?? []}};
      notify("工作区已恢复。", false);
    } catch (error) { notify(error.message); }
    finally {
      picker.value = "";
      showCurrent();
    }
  };
}
