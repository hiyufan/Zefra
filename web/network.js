const $ = (id) => document.getElementById(id);
const names = { inbounds: "入站", outbounds: "出站", routes: "路由" };
export const inboundName = (inbound) => inbound.tag ?? "in-" + inbound.port;
export const endpoint = (host, port) => (host.includes(":") ? "[" + host + "]" : host) + ":" + port;
export function inboundAccess(listen, port, source = "受信客户端的来源 IP") {
  if (!listen || !Number.isInteger(port) || port < 1 || port > 65535) return "";
  let host;
  try {
    host = new URL("http://" + endpoint(listen, port)).hostname;
  } catch {
    return "";
  }
  if (host.startsWith("127.") || host === "[::1]" || /^\[::ffff:7f[\da-f]{2}:/.test(host)) {
    return `TCP ${port} 仅供本机连接，无需对外放行。跨机使用时请先修改监听 IP。`;
  }
  return `在主机防火墙和云安全组核对 TCP ${port} 入站规则，仅允许${source}。`;
}
export async function checkLocalPorts(node, post) {
  const response = await post("/diagnostics/ports", { name: node.node, driver: node.driver, inbounds: node.inbounds });
  return (await response.json()).map(r => r.address + " · " + r.result).join("\n");
}
export function networkModel(node) {
  return {
    name: node.node ?? node.name,
    driver: node.driver,
    inbounds: node.inbounds,
    outbounds: node.outbounds ?? [],
    routes: node.routes ?? [],
  };
}
export function updateResource(model, kind, index, values) {
  const next = structuredClone(model);
  const item = { ...values };
  if (kind !== "routes") {
    item.tag = item.tag.trim();
    item.port = Number(item.port);
    if (kind === "outbounds") item.host = item.host.trim();

    const previous = next[kind][index];
    if (previous) {
      const field = kind === "inbounds" ? "inbound" : "outbound";
      const oldTag = kind === "inbounds" ? inboundName(previous) : previous.tag;
      for (const route of next.routes) {
        if (route[field] === oldTag) route[field] = item.tag;
      }
    }
  }
  if (index === -1) next[kind].push(item);
  else next[kind][index] = item;
  return next;
}

export function removeResource(model, kind, index, effectiveInbounds) {
  const item = model[kind][index];
  if (kind === "inbounds" && effectiveInbounds === 1) {
    throw new Error("节点至少需要保留一个入站。");
  }
  const referenced = model.routes.some(route =>
    (kind === "inbounds" && route.inbound === inboundName(item)) ||
    (kind === "outbounds" && route.outbound === item.tag)
  );
  if (referenced) {
    throw new Error("路由仍在使用此" + names[kind] + "，请先修改或删除对应路由。");
  }
  const next = structuredClone(model);
  next[kind].splice(index, 1);
  return next;
}

function button(text, onClick) {
  const el = document.createElement("button");
  el.className = "link";
  el.type = "button";
  el.textContent = text;
  el.onclick = onClick;
  return el;
}
function row(cells, actions) {
  const tr = $("resource-rows").insertRow();
  for (const value of cells) tr.insertCell().textContent = value;
  const td = tr.insertCell();
  td.className = "row-actions";
  td.append(...actions);
}
function field(label, name, value, options) {
  const wrapper = document.createElement("label");
  wrapper.textContent = label;
  const input = document.createElement(options ? "select" : "input");
  input.name = name;
  input.required = true;
  if (options) for (const [key, text] of options) input.add(new Option(text, key));
  if (name === "port") {
    input.type = "number";
    input.min = "1";
    input.max = "65535";
  }
  input.value = value;
  wrapper.append(input);
  $("resource-fields").append(wrapper);
}
export function manageNetwork({ path, nodes, node, base, pageAction, saveNode, nodeUrl, notify }) {
  const kind = path.slice(1),
    title = names[kind],
    model = networkModel(base),
    effective = networkModel(node);
  const protocolOptions = [
    ["socks5", "SOCKS5"],
    ["http", "HTTP CONNECT"],
  ];
  const picker = $("resource-node");
  for (const item of nodes) picker.add(new Option(item.node, item.node));
  picker.value = node.node;
  picker.onchange = () => location.assign(path + "?" + new URLSearchParams({ node: picker.value }));
  $("node-config").href = nodeUrl(node.node);
  const cols = {
    inbounds: ["名称", "协议", "监听地址", "出站"],
    outbounds: ["名称", "协议", "上游地址", "引用入站"],
    routes: ["入站", "监听地址", "出站", "上游地址"],
  };
  for (const name of [...cols[kind], "操作"]) {
    const th = document.createElement("th");
    th.textContent = name;
    $("resource-head").append(th);
  }
  const dialog = $("resource-dialog"),
    form = $("resource-form");
  $("cancel-resource").onclick = () => dialog.close();
  let editing = -1,
    deleting = false;
  function open(index = -1, remove = false) {
    editing = index;
    deleting = remove;
    const item = model[kind][index];
    $("dialog-title").textContent = (remove ? "删除" : item ? "编辑" : "添加") + title;
    $("submit-resource").textContent = remove ? "预演删除" : "预演变更";
    $("resource-error").textContent = "";
    $("resource-fields").replaceChildren();
    if (remove) {
      $("resource-fields").textContent =
        "删除 " +
        (kind === "routes"
          ? item.inbound + " → " + item.outbound
          : (item.tag ?? inboundName(item))) +
        "？";
    } else if (kind === "routes") {
      const available = model.inbounds.filter(
        (i) => !model.routes.some((r, j) => j !== index && r.inbound === inboundName(i)),
      );
      if (!available.length) {
        notify("每个入站已有路由，请编辑现有路由。");
        return;
      }
      field(
        "入站",
        "inbound",
        item?.inbound ?? inboundName(available[0]),
        available.map((i) => [
          inboundName(i),
          inboundName(i) + " · " + endpoint(i.listen ?? "127.0.0.1", i.port),
        ]),
      );
      const targets = model.outbounds.map((o) => [o.tag, o.tag + " · " + endpoint(o.host, o.port)]);
      field("出站", "outbound", item?.outbound ?? targets[0]?.[0] ?? "direct", [
        ...targets,
        ["direct", "direct · 直连"],
      ]);
    } else {
      let port = 1080;
      if (kind === "inbounds" && !item) while (effective.inbounds.some((i) => i.port === port)) port++;
      field("名称", "tag", item ? (kind === "inbounds" ? inboundName(item) : item.tag) : "");
      field("协议", "protocol", item?.protocol ?? "socks5", protocolOptions);
      if (kind === "inbounds") field("监听 IP", "listen", item?.listen ?? "127.0.0.1");
      else field("上游主机", "host", item?.host ?? "");
      field(kind === "inbounds" ? "监听端口" : "上游端口", "port", item?.port ?? port);
      if (kind === "inbounds") {
        const input = form.elements.namedItem("port");
        const listen = form.elements.namedItem("listen");
        const hint = document.createElement("p");
        hint.className = "hint";
        $("resource-fields").append(hint);
        function updatePortHint() {
          const used = effective.inbounds.find((entry, i) => i !== index && entry.port === input.valueAsNumber);
          const message = used ? "端口已分配给 " + inboundName(used) : "";
          input.setCustomValidity(message);
          $("resource-error").textContent = message;
          hint.textContent = inboundAccess(listen.value.trim(), input.valueAsNumber);
        }
        listen.oninput = input.oninput = updatePortHint;
        updatePortHint();
      }
    }
    dialog.showModal();
  }
  pageAction("添加" + title, () => open(), true);
  function actions(i) {
    if (i >= model[kind].length) {
      const link = document.createElement("a");
      link.href = "/chains";
      link.textContent = "管理链路";
      return [link];
    }
    return [button("编辑", () => open(i)), button("删除", () => open(i, true))];
  }
  if (kind === "outbounds") {
    const direct = effective.inbounds
      .map(inboundName)
      .filter((tag) => !effective.routes.some((r) => r.inbound === tag && r.outbound !== "direct"));
    row(["direct", "直连", "—", direct.join("、") || "—"], []);
  }
  for (const [i, item] of effective[kind].entries()) {
    if (kind === "inbounds") {
      const tag = inboundName(item);
      row(
        [
          tag,
          item.protocol.toUpperCase(),
          endpoint(item.listen ?? "127.0.0.1", item.port),
          effective.routes.find((r) => r.inbound === tag)?.outbound ?? "direct",
        ],
        actions(i),
      );
    } else if (kind === "outbounds") {
      row(
        [
          item.tag,
          item.protocol.toUpperCase(),
          endpoint(item.host, item.port),
          effective.routes
            .filter((r) => r.outbound === item.tag)
            .map((r) => r.inbound)
            .join("、") || "—",
        ],
        actions(i),
      );
    } else {
      const source = effective.inbounds.find((entry) => inboundName(entry) === item.inbound);
      const target = effective.outbounds.find((o) => o.tag === item.outbound);
      row(
        [
          item.inbound,
          endpoint(source.listen ?? "127.0.0.1", source.port),
          item.outbound,
          target ? endpoint(target.host, target.port) : "直连",
        ],
        actions(i),
      );
    }
  }
  $("resource-note").textContent = {
    routes: "未设置路由的入站使用 direct 直连。",
    outbounds: "多个入站可以共用同一个上游代理。",
    inbounds: "默认只监听本机。供其他节点连接时，请填写受控网络中的监听 IP。两种入站均无认证。",
  }[kind];
  if (kind === "routes" && !model.outbounds.length) {
    const link = document.createElement("a");
    link.href = "/outbounds?" + new URLSearchParams({ node: node.node });
    link.textContent = "配置上游出站 →";
    $("resource-note").append(" ", link);
  }
  form.onsubmit = async (event) => {
    event.preventDefault();
    form.inert = true;
    try {
      const next = deleting
        ? removeResource(model, kind, editing, effective.inbounds.length)
        : updateResource(model, kind, editing, Object.fromEntries(new FormData(form)));
      if (await saveNode(node.node, next)) location.reload();
    } catch (error) {
      $("resource-error").textContent = error.message;
    } finally {
      form.inert = false;
    }
  };
}
