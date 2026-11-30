import { endpoint } from "./network.js";

const $ = id => document.getElementById(id);
function el(tag, text, className) {
  const item = document.createElement(tag);
  if (text !== undefined) item.textContent = text;
  if (className) item.className = className;
  return item;
}
function button(text, action) {
  const item = el("button", text);
  item.type = "button";
  item.onclick = action;
  return item;
}
const role = (i, length) => i === 0 ? "入口" : i === length - 1 ? "落地" : "中转";

export function manageChains({ definition, nodes, saveFleet, pageAction, nodeUrl, notify, publishChain }) {
  const chains = definition.chains ?? [];
  const form = $("chain-form");
  let editing, hops;

  function nextPort(node) {
    let port = 1080;
    const used = new Set(nodes.find(n => n.node === node).inbounds.map(i => i.port));
    while (used.has(port)) port++;
    return port;
  }
  function newHop(node, first) {
    return { node, listen: first ? "127.0.0.1" : "", protocol: "socks5", port: nextPort(node) };
  }
  function draw() {
    const box = $("chain-hops");
    box.replaceChildren();
    $("chain-add").disabled = hops.length >= nodes.length;
    hops.forEach((hop, i) => {
      const row = el("fieldset");
      row.append(el("legend", (i + 1) + " · " + role(i, hops.length)));
      const fields = el("div", undefined, "hop-fields");
      function field(label, key, options) {
        const wrap = el("label", label);
        const input = el(options ? "select" : "input");
        input.setAttribute("aria-label", label);
        if (options) for (const option of options) input.add(new Option(option, option));
        if (key === "port") { input.type = "number"; input.min = 1; input.max = 65535; }
        input.required = key !== "host";
        input.value = hop[key] ?? "";
        if (key === "listen") input.placeholder = i ? "例如 10.0.0.2" : "127.0.0.1";
        if (key === "host") input.placeholder = "默认使用监听 IP";
        input.oninput = () => {
          if (key === "host" && !input.value.trim()) delete hop.host;
          else hop[key] = key === "port" ? Number(input.value) : input.value.trim();
          if (key === "node") draw();
        };
        wrap.append(input);
        fields.append(wrap);
      }
      field("节点", "node", nodes.map(n => n.node).filter(n => n === hop.node || !hops.some(h => h.node === n)));
      field("入站协议", "protocol", ["socks5", "http"]);
      field("监听 IP", "listen");
      field("端口", "port");
      if (i) field("上一跳连接地址（可选）", "host");
      const port = fields.querySelector('input[type="number"]');
      const hint = el("small");
      function checkPort() {
        const existing = chains[editing]?.hops.find(h => h.node === hop.node);
        const collision = nodes.find(n => n.node === hop.node).inbounds.some(i => i.port === hop.port && i.port !== existing?.port);
        const message = collision ? "端口 " + hop.port + " 已分配给此节点的其他入站" : "";
        port.setCustomValidity(message);
        hint.textContent = message;
      }
      port.addEventListener("input", checkPort);
      checkPort();
      row.append(fields, hint);
      const controls = el("div", undefined, "actions");
      function move(offset) {
        const j = i + offset;
        [hops[i], hops[j]] = [hops[j], hops[i]];
        draw();
      }
      if (i) controls.append(button("上移", () => move(-1)));
      if (i + 1 < hops.length) controls.append(button("下移", () => move(1)));
      if (hops.length > 2) controls.append(button("移除此跳", () => { hops.splice(i, 1); draw(); }));
      row.append(controls);
      box.append(row);
    });
  }
  function open(index) {
    if (nodes.length < 2) return notify("请先在节点清单中添加第二台机器。");
    editing = index;
    const chain = chains[index];
    hops = chain ? structuredClone(chain.hops) : nodes.slice(0, 2).map((n, i) => newHop(n.node, !i));
    $("chain-name").value = chain?.name ?? "";
    $("chain-form-title").textContent = chain ? "编辑链路" : "新建链路";
    $("chain-error").textContent = "";
    form.hidden = false;
    $("chain-list").hidden = true;
    draw();
    $("chain-name").focus();
  }
  function close() {
    form.hidden = true;
    $("chain-list").hidden = false;
  }
  $("chain-add").onclick = () => {
    const next = nodes.find(n => !hops.some(h => h.node === n.node));
    hops.push(newHop(next.node, false));
    draw();
  };
  $("chain-cancel").onclick = close;
  async function save(next, context) {
    const saved = await saveFleet({ ...definition, chains: next }, context);
    if (saved) location.reload();
  }
  form.onsubmit = async event => {
    event.preventDefault();
    const chain = { name: $("chain-name").value.trim(), hops: structuredClone(hops) };
    delete chain.hops[0].host;
    const next = chains.slice();
    next[editing] = chain;
    $("chain-error").textContent = "";
    form.inert = true;
    try { await save(next, "多机链路 · " + chain.name); }
    catch (error) { $("chain-error").textContent = error.message; }
    finally { form.inert = false; }
  };
  pageAction("新建链路", () => open(chains.length), true);
  if (new URLSearchParams(location.search).has("new")) open(chains.length);
  const list = $("chain-list");
  if (!chains.length) {
    const empty = el("section", undefined, "card");
    empty.append(el("h2", "尚无多机链路"), el("p", "选择两台机器可建立入口和落地，添加更多机器可串联中转。"));
    const example = el("a", "下载三跳示例清单");
    example.href = "/examples/chain.yaml";
    example.download = "chain.yaml";
    empty.append(example);
    list.append(empty);
  }
  chains.forEach((chain, index) => {
    const card = el("article", undefined, "card chain-card");
    card.append(el("h2", chain.name));
    const path = el("ol", undefined, "hop-path");
    chain.hops.forEach((hop, i) => {
      const item = el("li");
      const link = el("a", hop.node);
      link.href = nodeUrl(hop.node);
      item.append(el("small", role(i, chain.hops.length)), link,
        el("code", hop.protocol.toUpperCase() + " · " + endpoint(hop.host ?? hop.listen, hop.port)));
      path.append(item);
    });
    const actions = el("div", undefined, "actions");
    actions.append(button("发布与恢复", () => publishChain(chain)), button("编辑链路", () => open(index)), button("删除链路", async () => {
      list.inert = true;
      try { await save(chains.filter((_, i) => i !== index), "删除链路 · " + chain.name); }
      catch (error) { notify(error.message); }
      finally { list.inert = false; }
    }));
    card.append(path, actions);
    list.append(card);
  });
}
