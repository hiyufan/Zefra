import { endpoint } from "./network.js";

const status = { added: "新增节点", removed: "移除节点", modified: "修改节点", unchanged: "节点未变" };

function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function describe(path) {
  if (!path) return "无此入站";
  const upstream = path.upstream;
  const exit = upstream ? upstream.protocol.toUpperCase() + " " + endpoint(upstream.host, upstream.port) : "直连";
  return path.protocol.toUpperCase() + " " + path.listen + " → " + exit;
}

function pathRow(line) {
  const row = el("div", undefined, "plan-line");
  row.append(el("strong", line.inbound));
  if (line.changed) row.append(el("p", "当前　" + describe(line.before)));
  row.append(el("p", (line.changed ? "候选　" : "") + describe(line.after)));
  return row;
}

function group(title) {
  const section = el("details");
  section.append(el("summary", title));
  return section;
}

function nodeSection(node) {
  const section = el("section", undefined, "plan-node");
  section.append(el("h3", node.node + " · " + status[node.status]));
  const stable = node.lines.filter(line => !line.changed);
  for (const line of node.lines) if (line.changed) section.append(pathRow(line));
  if (stable.length) {
    const list = group("未变线路（" + stable.length + "）");
    for (const line of stable) list.append(pathRow(line));
    section.append(list);
  }
  if (node.native) {
    const details = group("对照原生配置");
    // Render potentially long config files only when the reader expands them.
    details.ontoggle = () => {
      if (!details.open || details.childElementCount > 1) return;
      const grid = el("div", undefined, "plan-files");
      for (const [label, artifact] of [["当前", node.native.before], ["候选", node.native.after]]) {
        if (!artifact) continue;
        const file = el("div");
        const pre = el("pre", artifact.content);
        pre.tabIndex = 0;
        file.append(el("h4", label + " · " + artifact.filename), pre);
        grid.append(file);
      }
      details.append(grid);
    };
    section.append(details);
  } else if (node.status === "modified") {
    section.append(el("p", "原生配置内容未变。", "hint"));
  }
  return section;
}

export function confirmPlan(nodes, candidateLabel, saveLabel, importSummary) {
  const dialog = document.getElementById("change-plan");
  const body = document.getElementById("plan-nodes");
  const changed = nodes.filter(n => n.status !== "unchanged");
  const stable = nodes.filter(n => n.status === "unchanged");
  const lines = changed.reduce((total, n) => total + n.lines.filter(l => l.changed).length, 0);
  document.getElementById("plan-context").textContent = candidateLabel;
  document.getElementById("plan-counts").textContent =
    lines + " 条线路变化 · " + changed.filter(n => n.native).length + " 个节点的原生配置变化";
  body.replaceChildren(...changed.map(nodeSection));
  if (importSummary) body.prepend(importSummary);
  if (!changed.length) body.append(el("p", "两份清单的节点配置相同。"));
  if (stable.length) {
    const list = group("未变节点（" + stable.length + "）");
    list.append(...stable.map(nodeSection));
    body.append(list);
  }
  document.getElementById("plan-save").textContent = saveLabel;
  dialog.returnValue = "";
  return new Promise(resolve => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "save"), { once: true });
    dialog.showModal();
    body.scrollTop = 0;
  });
}
