import { endpoint, inboundAccess } from "./network.js";

const $ = id => document.getElementById(id);

export function publishDialog({bindings, revision}) {
  const dialog = $("publish-dialog"), form = $("publish-form");
  const fields = $("publish-logins"), feedback = $("publish-result");
  const publish = $("publish-start"), restore = $("publish-restore"), token = $("publish-token");
  let chain, receipt, busy = false, updated = false;

  function render(record) {
    receipt = record;
    feedback.textContent = record ? [
      record.status + " · " + record.id, record.message,
      ...record.nodes.map(n => n.node + " · " + n.phase + " · 活动版本 " +
        (n.active === "none" ? "无" : n.active ?? "未确认")),
    ].filter(Boolean).join("\n") : "尚无发布记录。";
    restore.hidden = !record || !record.nodes.some(n => n.switched) && !["发布中", "恢复中"].includes(record.status);
  }
  async function read(name) {
    const response = await fetch("/workspace/publish?" + new URLSearchParams({chain:name}), {cache:"no-store"});
    if (!response.ok) throw new Error(await response.text());
    const record = await response.json();
    if (dialog.open && chain.name === name) render(record);
  }
  dialog.addEventListener("cancel", e => { if (busy) e.preventDefault(); });
  dialog.addEventListener("close", () => {fields.replaceChildren(); token.value = ""; if (updated) location.reload();});
  $("publish-close").onclick = () => dialog.close();
  form.onsubmit = async event => {
    event.preventDefault();
    const recovering = event.submitter === restore;
    busy = true;
    form.inert = true;
    const passwords = Object.fromEntries([...fields.querySelectorAll("input")].map(el => [el.dataset.node,el.value]));
    const headers = {"Content-Type":"application/json"};
    if (token.value) headers["X-Zefra-SSH-Token"] = token.value;
    const payload = {revision,chain:chain.name,passwords,restore:recovering ? receipt.id : null};
    fields.querySelectorAll("input").forEach(el => {el.value = "";});
    token.value = "";
    feedback.textContent = recovering ? "正在恢复上一版…" : "正在逐台校验并从落地向入口切换…";
    const name = chain.name;
    try {
      const response = await fetch("/workspace/publish", {method:"POST",headers,body:JSON.stringify(payload)});
      if (!response.ok) throw new Error(await response.text() || response.statusText);
      const completed = await response.json();
      if (completed.workspace_revision != null) {revision = completed.workspace_revision; updated = true;}
      render(completed);
    } catch (error) {
      try { await read(name); } catch {}
      feedback.textContent = error.message + "\n" + feedback.textContent;
    } finally { form.inert = busy = false; }
  };
  return async selected => {
    chain = selected;
    receipt = null;
    const name = chain.name;
    $("publish-title").textContent = "发布链路 · " + name;
    $("publish-ports").replaceChildren(...chain.hops.map((hop, index) => {
      const item = document.createElement("li");
      const previous = chain.hops[index - 1];
      const direction = previous ? previous.node + " → " + hop.node : "入口 " + hop.node + " 监听";
      const source = previous ? "上一跳 " + previous.node + " 的实际出口 IP" : undefined;
      item.textContent = direction + " · " + endpoint(hop.host ?? hop.listen, hop.port) + "。"
        + inboundAccess(hop.listen, hop.port, source);
      return item;
    }));
    fields.replaceChildren();
    token.value = "";
    restore.hidden = true;
    publish.disabled = true;
    dialog.showModal();
    feedback.textContent = "正在读取节点和上次发布记录…";
    try {
      const options = await fetch("/ssh/options");
      if (!options.ok) throw new Error("此控制机不支持 SSH 发布");
      const enabled = (await options.json()).operator_token;
      token.required = enabled;
      $("publish-token-label").hidden = !enabled;
      await read(name);
      if (!dialog.open || chain.name !== name) return;
      const targets = new Set([...chain.hops.map(h=>h.node), ...(receipt?.nodes ?? []).map(h=>h.node)]);
      for (const node of targets) {
        const binding = bindings.find(b=>b.node === node);
        if (!binding) continue;
        const label = document.createElement("label");
        label.textContent = node + " · " + (binding.user ? binding.user+"@" : "") + binding.host;
        if (binding.auth === "password") {
          const input = document.createElement("input");
          input.type = "password"; input.autocomplete = "off";
          input.dataset.node = node; input.placeholder = "本次 SSH 密码";
          label.append(input);
        }
        fields.append(label);
      }
      const missing = chain.hops.filter(h=>!bindings.some(b=>b.node===h.node)).map(h=>h.node);
      if (missing.length) feedback.textContent += "\n请先绑定 SSH：" + missing.join("、");
      publish.disabled = Boolean(missing.length);
    } catch (error) { feedback.textContent = error.message; }
  };
}
