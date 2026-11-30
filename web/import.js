import { clientEntrypoints } from "./scenes.js";
import { checkLocalPorts } from "./network.js";
import { confirmPlan } from "./changes.js";

function el(tag, text) {
  const item = document.createElement(tag);
  if (text !== undefined) item.textContent = text;
  return item;
}

function localCheck(nodes, post) {
  const details = el("details");
  details.append(el("summary", "核对本机监听端口"));
  details.append(el("p", "选择将部署在面板主机上的节点。已占用的端口也可能属于正在运行的内核。"));
  const menu = el("select");
  menu.setAttribute("aria-label", "本机部署节点");
  for (const node of nodes) menu.add(new Option(node.node, node.node));
  const check = el("button", "检查本机端口");
  check.type = "button";
  const result = el("output");
  menu.onchange = () => { result.textContent = ""; };
  check.onclick = async () => {
    check.disabled = menu.disabled = true;
    try { result.textContent = await checkLocalPorts(nodes[menu.selectedIndex], post); }
    catch (error) { result.textContent = error.message; }
    finally { check.disabled = menu.disabled = false; }
  };
  details.append(menu, check, result);
  return details;
}

export function compatibleImportData(current, before, reviewed) {
  const incoming = reviewed.nodes;
  const old = new Map(before.map(n => [n.node,n]));
  const compatible = new Set(incoming.filter(n => {
    const prior = old.get(n.node);
    return prior?.driver === n.driver && prior.desired_sha256 === n.desired_sha256;
  }).map(n => n.node));
  const reports = current.reports.filter(r => compatible.has(r.node));
  const draft = current.clientDraft;
  const entries = {};
  for (const { key, node } of clientEntrypoints(incoming, reviewed.fleet)) {
    if (compatible.has(node.node) && Object.hasOwn(draft?.entries ?? {}, key)) entries[key] = draft.entries[key];
  }
  const count = Object.keys(entries).length;
  return {
    ...(current.machines ? {machines:current.machines.filter(m => compatible.has(m.node))} : {}),
    allCompatible: compatible.size === before.length && compatible.size === incoming.length,
    reports,
    clientDraft: count ? {...draft, entries} : null,
  };
}

function importImpact(current, before, reviewed, post) {
  const incoming = reviewed.nodes;
  const retained = compatibleImportData(current, before, reviewed);
  const reportNodes = new Set(retained.reports.map(r => r.node));
  const draft = current.clientDraft;
  const entries = retained.clientDraft?.entries ?? {};
  const count = Object.keys(entries).length;
  const draftCount = Object.keys(draft?.entries ?? {}).length;
  const section = el("section");
  section.className = "import-impact";
  section.append(el("h3", "导入影响"));
  const inbounds = ns => ns.reduce((n,node) => n + node.inbounds.length, 0);
  section.append(el("p", "节点 "+before.length+" → "+incoming.length+"，入站 "+inbounds(before)+" → "+inbounds(incoming)));
  const keep = el("input");
  keep.type = "checkbox";
  keep.checked = retained.allCompatible;
  const label = el("label");
  label.append(keep, "同一批机器，沿用配置一致节点的报告和客户端草稿");
  if (current.machines?.length) label.append("及 SSH 绑定");
  if (current.reports.length || draft || current.machines?.length) section.append(label);
  const summary = el("p");
  summary.setAttribute("aria-live","polite");
  const removed = el("details");
  const removedList = el("ul");
  removed.append(el("summary", "查看将移除的数据"), removedList);
  function show() {
    const keptReports = keep.checked ? retained.reports.length : 0;
    const keptEntries = keep.checked ? count : 0;
    removedList.replaceChildren();
    for (const r of current.reports) if (!(keep.checked && reportNodes.has(r.node))) {
      removedList.append(el("li", "节点报告 · " + r.node));
    }
    for (const [key, entry] of Object.entries(draft?.entries ?? {})) {
      if (!(keep.checked && Object.hasOwn(entries, key))) removedList.append(el("li", "入口草稿 · " + entry.name));
    }
    for (const m of current.machines ?? []) {
      if (!(keep.checked && retained.machines.some(r=>r.node===m.node))) removedList.append(el("li","SSH 绑定 · "+m.node));
    }
    removed.hidden = !removedList.childElementCount;
    summary.textContent = "节点报告保留 "+keptReports+"、移除 "+(current.reports.length-keptReports)+
      "；客户端入口草稿保留 "+keptEntries+"、移除 "+(draftCount-keptEntries)+"。";
    if (current.machines?.length) summary.textContent += " SSH 绑定保留 "+(keep.checked ? retained.machines.length : 0)+" / "+current.machines.length+"。";
  }
  keep.onchange = show;
  show();
  section.append(summary, removed, localCheck(incoming, post));
  return {
    section,
    carryOver: () => ({ ...(current.machines ? {machines:keep.checked ? retained.machines : []} : {}), reports: keep.checked ? retained.reports : [], clientDraft: keep.checked ? retained.clientDraft : null }),
  };
}

export async function importManifest(file, workspace, nodes, post, compare, commit) {
  const candidate = {manifest:await file.text(), filename:file.name, source:"导入清单", reports:[]};
  const [reviewed, response] = await Promise.all([
    compare(candidate),
    post("/fleet/plan", {before:workspace.manifest, after:candidate.manifest}),
  ]);
  const impact = importImpact(workspace, nodes, reviewed, post);
  if (!await confirmPlan(await response.json(), "导入 "+file.name, "导入这份清单", impact.section)) return false;
  await commit({...candidate, ...impact.carryOver()});
  return true;
}
