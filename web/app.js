import { publishDialog } from "./publish.js";
import { openBackups } from "./backups.js";
import { openUpdates } from "./updates.js";
import { importManifest } from "./import.js";
import { openDiagnostics } from "./diagnostics.js";
import { openSubscriptions } from "./scenes.js";
import { machineDialog } from "./machines.js";
import { manageChains } from "./chains.js";
import { confirmPlan } from "./changes.js";
import { openEditor } from "./editor.js";

import { manageNetwork } from "./network.js";
const pages = {
  "/nodes": "节点清单",
  "/editor": "节点配置",
  "/inbounds": "入站",
  "/outbounds": "出站",
  "/routes": "路由",
  "/chains": "多机链路",
  "/clients": "客户端订阅",
  "/diagnostics": "网络诊断",
  "/backups": "备份与恢复",
  "/updates": "面板更新",
};
const path = location.pathname === "/" ? "/nodes" : location.pathname;
const legacyWorkspaceKey = "zefra.workspace.v1";
const legacyDraftKey = "zefra.client-draft.v1";
const driverNames = { shoes: "Shoes", xray: "Xray", "sing-box": "sing-box" };
const $ = (id) => document.getElementById(id);
const draftKey = "zefra.client-draft.v2";
let revision;
let workspace;
let nodes;
let definition;
let openMachine;

function element(tag, text, className) {
  const el = document.createElement(tag);
  if (text !== undefined) el.textContent = text;
  if (className) el.className = className;
  return el;
}
function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS(svg.namespaceURI, "use");
  use.setAttribute("href", "#" + name);
  svg.append(use);
  return svg;
}
function notify(message, error = true) {
  $("notice").hidden = !message;
  $("notice").textContent = message;
  $("notice").classList.toggle("success", !error);
}
async function post(route, body) {
  const response = await fetch(route, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw new Error((await response.text()) || response.statusText);
  return response;
}
function download(filename, content) {
  const url = URL.createObjectURL(new Blob([content], { type: "text/plain;charset=utf-8" }));
  const link = element("a");
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
async function compare(candidate) {
  const response = await post("/fleet/workspace", {
    manifest: candidate.manifest,
    reports: candidate.reports,
  });
  return response.json();
}
function saveDraft(draft) {
  workspace.clientDraft = draft;
  if (draft) sessionStorage.setItem(draftKey, JSON.stringify({revision, draft}));
  else sessionStorage.removeItem(draftKey);
}
async function commit(candidate) {
  const expected = revision;
  const reviewed = await compare(candidate);
  const {manifest, filename, source, edited = false, reports, machines = []} = candidate;
  const response = await post("/workspace", {
    revision: expected, workspace: {manifest, filename, source, edited, reports, machines},
  });
  revision = await response.json();
  workspace = candidate;
  nodes = reviewed.nodes;
  definition = reviewed.fleet;
  saveDraft(candidate.clientDraft ?? null);
}
async function loadWorkspace() {
  const response = await fetch("/workspace", {cache: "no-store"});
  if (!response.ok) throw new Error(await response.text());
  const snapshot = await response.json();
  revision = snapshot.revision;
  const legacy = sessionStorage.getItem(legacyWorkspaceKey);
  const legacyWorkspace = () => {
    const saved = JSON.parse(legacy);
    if (!Object.hasOwn(saved, "clientDraft")) {
      saved.clientDraft = JSON.parse(sessionStorage.getItem(legacyDraftKey) ?? "null");
    }
    return saved;
  };
  function finishMigration() {
    sessionStorage.removeItem(legacyWorkspaceKey);
    sessionStorage.removeItem(legacyDraftKey);
  }
  if (legacy && !snapshot.workspace) {
    const candidate = legacyWorkspace();
    try {
      await commit(candidate);
      finishMigration();
    } catch (error) {
      workspace = candidate;
      ({nodes, fleet: definition} = await compare(candidate));
      notify("旧标签页数据仍保留，可在节点清单导出 YAML。迁入失败：" + error.message);
    }
    return;
  }
  if (snapshot.workspace) {
    workspace = snapshot.workspace;
    if (legacy) pageAction("迁入旧标签页数据", async () => {
      try {
        if (await previewAndCommit(legacyWorkspace(), "用旧标签页的清单、报告及 SSH 绑定替换数据库工作区", "确认替换")) {
          finishMigration();
          location.reload();
        }
      } catch (error) { notify(error.message); }
    });
  } else {
    const example = await fetch("/example.yaml");
    if (!example.ok) throw new Error("示例清单加载失败");
    workspace = {manifest: await example.text(), filename: "fleet.yaml", source: "仓库示例", reports: []};
    const draft = sessionStorage.getItem(legacyDraftKey);
    if (draft) {
      saveDraft(JSON.parse(draft));
      sessionStorage.removeItem(legacyDraftKey);
    }
  }
  const saved = JSON.parse(sessionStorage.getItem(draftKey) ?? "null");
  workspace.clientDraft = saved?.revision === revision ? saved.draft : null;
  ({nodes, fleet: definition} = await compare(workspace));
}
function nodeUrl(name) {
  return "/editor?" + new URLSearchParams({ node: name });
}
function currentLink(text, href, className) {
  const link = element("a", text, className);
  link.href = href;
  return link;
}
function pageAction(text, action, primary = false, glyph) {
  const el = typeof action === "string" ? currentLink(text, action) : element("button", text);
  if (typeof action === "function") el.onclick = action;
  el.className = primary ? "button primary" : "button";
  if (glyph) el.prepend(icon(glyph));
  $("actions").append(el);
}
function diskStatus(node) {
  const report = node.observation;
  if (!report) return ["待导入报告", "neutral"];
  if (report.disk_sha256 === null) return ["文件缺失", "warn"];
  return report.disk_sha256 === node.desired_sha256 ? ["一致", "ok"] : ["有差异", "warn"];
}
function addCell(row, child) {
  const td = row.insertCell();
  if (typeof child === "string") td.textContent = child;
  else td.append(child);
  return td;
}
function pill(text, tone) {
  return element("span", text, "pill " + tone);
}
function renderInventory() {
  const filter = $("search").value.trim().toLowerCase(),
    driver = $("core-filter").value;
  const visible = nodes.filter(n =>
    n.node.toLowerCase().includes(filter) && (!driver || driverNames[n.driver] === driver)
  );
  $("node-rows").replaceChildren();
  for (const n of visible) {
    const row = $("node-rows").insertRow();
    addCell(row, currentLink(n.node, nodeUrl(n.node), "node-link"));
    addCell(row, driverNames[n.driver]);
    addCell(
      row,
      n.inbounds.map((i) => i.protocol.toUpperCase() + " · " + i.port).join(" / "),
    ).className = "mono";
    const binding = workspace.machines?.find(m => m.node === n.node);
    addCell(row, binding ? pill("已绑定", "ok") : pill("未接入", "neutral"));
    const link = currentLink("编辑", nodeUrl(n.node), "action-link");
    link.setAttribute("aria-label", "编辑 " + n.node);
    const actions = addCell(row, link);
    const action = element("button", binding ? "检查连接" : "SSH 接入", "link");
    action.onclick = () => openMachine(n.node, binding, Boolean(binding));
    actions.append(" ",action);
    if (binding) {
      const update = element("button", "更新节点工具", "link");
      update.onclick = () => openMachine(n.node,binding);
      actions.append(" ",update);
      row.cells[0].append(element("small",binding.machine.hostname+" · "+binding.machine.arch+" · Zefra "+binding.machine.version),
        element("small","最近 SSH 核对 "+new Date(binding.checkedAt).toLocaleString()),
        element("small","远端内核："+(binding.machine.cores.join("、") || "PATH 中未发现")));
    }
  }
  $("no-match").hidden = visible.length !== 0;
}
function renderReview() {
  for (const n of nodes) {
    const row = $("report-rows").insertRow(),
      report = n.observation;
    const cell = addCell(row, currentLink(n.node, nodeUrl(n.node), "node-link"));
    cell.append(element("small", driverNames[n.driver]));
    const hash = addCell(row, element("code", n.desired_sha256.slice(0, 12)));
    hash.title = n.desired_sha256;
    const disk = addCell(row, pill(...diskStatus(n)));
    if (report?.disk_sha256) {
      disk.append(element("small", report.disk_sha256.slice(0, 12), "mono"));
      disk.title = report.disk_sha256;
    }
    const tcp = row.insertCell();
    if (!report) tcp.textContent = "—";
    else if (report.desired_sha256 !== n.desired_sha256 || report.driver !== n.driver)
      tcp.textContent = "报告来自另一版声明";
    else
      for (const listener of report.listeners)
        tcp.append(element("div", listener.port + (listener.reachable ? " 可连接" : " 未连通")));
    addCell(
      row,
      report ? new Date(report.observed_at).toLocaleString("zh-CN", { hour12: false }) : "—",
    );
  }
}
function exportWorkspace() {
  download(workspace.filename, workspace.manifest);
}
async function previewAndCommit(candidate, context, saveLabel) {
  const response = await post("/fleet/plan", { before: workspace.manifest, after: candidate.manifest });
  if (!await confirmPlan(await response.json(), context, saveLabel)) return false;
  await commit(candidate);
  return true;
}
function nodeDraft(original, changed) {
  const draft = structuredClone(definition);
  if (original === null && revision === 0 && workspace.source === "仓库示例") return {version:1,nodes:[changed]};
  if (original === null) draft.nodes.push(changed);
  else {
    draft.nodes[draft.nodes.findIndex(n => n.name === original)] = changed;
    for (const chain of draft.chains ?? [])
      for (const hop of chain.hops) if (hop.node === original) hop.node = changed.name;
  }
  return draft;
}
async function saveFleet(draft, context, reports = workspace.reports, machines = workspace.machines) {
  const response = await post("/fleet/export", draft);
  return previewAndCommit({
    ...workspace,
    filename: workspace.filename.replace(/\.json$/i, ".yaml"),
    manifest: await response.text(),
    reports,
    edited: true,
    machines,
  }, context, "保存到清单");
}
function saveNode(original, changed) {
  const reports = workspace.reports.filter((r) => r.node !== original || changed.name === original);
  const machines = workspace.machines?.map(m => m.node === original ? {...m,node:changed.name} : m);
  return saveFleet(nodeDraft(original, changed), "编辑节点 · " + changed.name, reports, machines);
}
async function init() {
  document.title = "Zefra · " + pages[path];
  $("heading").textContent = $("crumb").textContent = pages[path];
  document
    .querySelector(`nav a[href="${path === "/editor" ? "/nodes" : path}"]`)
    .setAttribute("aria-current", "page");
  if (path === "/backups") {
    document.querySelector(".filetag").hidden = true;
    $("context").textContent = "迁移节点清单、SSH 绑定和部署报告。";
    return openBackups({post, download, notify});
  }
  if (path === "/updates") {
    $("context").textContent = "更新本机控制面，保留当前工作区。";
    document.querySelector(".filetag").hidden = true;
    return openUpdates();
  }
  await loadWorkspace();
  $("filename").textContent = workspace.filename;
  $("context").textContent =
    "当前清单 · " + workspace.source + (workspace.edited ? " · 已编辑" : "");
  const requested = new URLSearchParams(location.search).get("node");
  const last = sessionStorage.getItem("zefra.active-node");
  const active = requested ?? (nodes.some((n) => n.node === last) ? last : nodes[0].node);
  if (nodes.some((n) => n.node === active)) sessionStorage.setItem("zefra.active-node", active);
  for (const tab of ["/inbounds", "/outbounds", "/routes"]) {
    document.querySelector(`nav a[href="${tab}"]`).href =
      tab + "?" + new URLSearchParams({ node: active });
  }
  const importFleet = () => $("import-manifest").click();
  if (path === "/nodes") {
    openMachine = machineDialog({nodes, async save(node, binding, create, selectedCore) {
      const machines = [...(workspace.machines ?? []).filter(m => m.node !== node), {node,...binding}];
      let manifest = workspace.manifest;
      if (create) {
        const added = {name:node,driver:selectedCore || binding.machine.cores[0] || "shoes",inbounds:[{protocol:"socks5",port:1080}]};
        manifest = await (await post("/fleet/export",nodeDraft(null,added))).text();
      }
      await commit({...workspace, manifest, machines, source:create && !revision ? "SSH 接入" : workspace.source, edited:create || workspace.edited,
        filename:create ? workspace.filename.replace(/\.json$/i,".yaml") : workspace.filename});
    }});
    const url = new URL(location.href);
    if (url.searchParams.get("setup") === "ssh") {
      openMachine(null, null);
      url.searchParams.delete("setup");
      history.replaceState(null, "", url);
    }
    if (!revision && !sessionStorage.getItem("zefra.view-example")) {
      $("context").textContent = "尚未接入机器";
      document.querySelector(".filetag").hidden = true;
      $("onboarding").hidden = false;
      $("first-import").onclick = importFleet;
      $("view-example").onclick = () => {
        sessionStorage.setItem("zefra.view-example", "1");
        location.reload();
      };
      pageAction("手动新增节点", "/editor?new=1");
      return;
    }
    $("inventory").hidden = false;
    pageAction("导入清单", importFleet, false, "upload");
    pageAction("导出清单", exportWorkspace);
    pageAction("新增节点", "/editor?new=1");
    pageAction("SSH 接入机器", () => openMachine(null,null), true);
    $("search").oninput = $("core-filter").onchange = renderInventory;
    renderInventory();
  } else if (path === "/chains") {
    $("chains").hidden = false;
    manageChains({ definition, nodes, saveFleet, pageAction, nodeUrl, notify, publishChain: publishDialog({bindings: workspace.machines ?? [], revision}) });
  } else if (path === "/clients") {
    $("subscriptions").hidden = false;
    await openSubscriptions({nodes, definition, post, download, clientDraft: workspace.clientDraft, saveDraft});
  } else if (path === "/diagnostics") {
    $("diagnostics").hidden = false;
    openDiagnostics(nodes, post);
    renderReview();
    $("choose-reports").onclick = () => $("import-reports").click();
    if (location.hash === "#review") {
      $("review").open = true;
      $("review").scrollIntoView();
    }
  } else if (["/inbounds", "/outbounds", "/routes"].includes(path)) {
    const node = nodes.find((n) => n.node === active);
    if (!node) throw new Error("当前清单中没有这个节点，请从节点清单重新选择。");
    $("resource").hidden = false;
    manageNetwork({ path, nodes, node, base: definition.nodes.find(n => n.name === active), pageAction, saveNode, notify, nodeUrl });
  } else {
    $("studio").hidden = false;
    pageAction("返回节点清单", "/nodes");
    pageAction("导出整份清单", exportWorkspace);
    openEditor({ nodes, active, base: definition.nodes.find(n => n.name === active), nodeDraft, saveNode, post, download, notify, nodeUrl });
  }
}
$("import-manifest").onchange = async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  try {
    if (await importManifest(file, workspace, nodes, post, compare, commit)) location.reload();
  } catch (error) {
    notify(error.message);
  } finally {
    event.target.value = "";
  }
};
$("import-reports").onchange = async (event) => {
  try {
    const files = Array.from(event.target.files);
    if (!files.length) return;
    const incoming = await Promise.all(
      files.map(async (file) => {
        try {
          return JSON.parse(await file.text());
        } catch {
          throw new Error("无法读取 JSON 报告：" + file.name);
        }
      }),
    );
    const names = new Set(incoming.map((r) => r?.node));
    await commit({
      ...workspace,
      reports: [...workspace.reports.filter((r) => !names.has(r.node)), ...incoming],
    });
    history.replaceState(null, "", "#review");
    location.reload();
  } catch (error) {
    notify(error.message);
    event.target.value = "";
  }
};
init().catch((error) => notify(error.message));
