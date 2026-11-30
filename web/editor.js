const $ = (id) => document.getElementById(id);
export function openEditor({ nodes, active, base, nodeDraft, saveNode, post, download, notify, nodeUrl }) {
  const query = new URLSearchParams(location.search),
    isNew = query.has("new");
  const selected = isNew ? null : nodes.find((n) => n.node === active);
  if (!isNew && !selected) {
    $("studio").hidden = true;
    throw new Error("当前清单中找不到这个节点。");
  }
  if (isNew) base = null;
  const picker = $("target-node");
  for (const n of nodes) picker.add(new Option(n.node, nodeUrl(n.node)));
  picker.add(new Option("新增节点", "/editor?new=1"));
  picker.value = selected ? nodeUrl(selected.node) : "/editor?new=1";
  picker.onchange = () => location.assign(picker.value);
  let name = "edge-" + String(nodes.length + 1).padStart(2, "0");
  while (nodes.some((n) => n.node === name)) name += "-new";
  $("nodeName").value = selected?.node ?? name;
  $("driver").value = selected?.driver ?? "shoes";
  $("context").textContent += " / " + (selected?.node ?? "新增节点");
  let revision = 0,
    result = null,
    tab = "native";
  function read() {
    return {
      name: $("nodeName").value.trim(),
      driver: $("driver").value,
      inbounds: base?.inbounds ?? [{ protocol: "socks5", port: 1080 }],
      outbounds: base?.outbounds ?? [],
      routes: base?.routes ?? [],
    };
  }
  function showCode() {
    $("tab-native").setAttribute("aria-pressed", String(tab === "native"));
    $("tab-yaml").setAttribute("aria-pressed", String(tab === "yaml"));
    $("code").textContent = result
      ? tab === "native"
        ? result.artifact.content
        : result.manifest
      : "";
    $("artifact-name").textContent = result
      ? tab === "native"
        ? result.artifact.filename
        : "fleet.yaml"
      : "";
  }
  async function refresh() {
    const current = ++revision;
    result = null;
    showCode();
    notify("");
    $("native").disabled = $("manifest").disabled = $("save").disabled = true;
    if (!$("editor-form").checkValidity()) {
      notify("请填写节点名称。");
      return;
    }
    try {
      const node = read();
      const response = await post("/preview?" + new URLSearchParams({node: node.name}), nodeDraft(selected?.node ?? null, node));
      const preview = await response.json();
      if (current !== revision) return;
      result = preview;
      showCode();
      $("native").disabled = $("manifest").disabled = false;
      if (nodes.some((n) => n.node === node.name && n.node !== selected?.node)) {
        notify("当前清单已使用这个节点名称。");
        return;
      }
      $("save").disabled = false;
    } catch (error) {
      if (current === revision) notify(error.message);
    }
  }
  const summary = $("node-inbound-summary");
  if (selected) {
    const link = document.createElement("a");
    link.textContent = "管理入站 →";
    link.href = "/inbounds?" + new URLSearchParams({ node: selected.node });
    summary.append(link);
  } else {
    summary.textContent = "初始入站：SOCKS5 · 127.0.0.1:1080。保存后可在「入站」修改。";
  }
  $("editor-form").oninput = refresh;
  $("editor-form").onsubmit = async (event) => {
    event.preventDefault();
    if ($("save").disabled) return;
    const node = read();
    $("studio").inert = true;
    try {
      if (await saveNode(selected?.node ?? null, node)) location.assign(nodeUrl(node.name) + "&saved=1");
    } catch (error) {
      notify(error.message);
    } finally {
      $("studio").inert = false;
    }
  };
  $("tab-native").onclick = () => {
    tab = "native";
    showCode();
  };
  $("tab-yaml").onclick = () => {
    tab = "yaml";
    showCode();
  };
  $("manifest").onclick = () => download("fleet.yaml", result.manifest);
  $("native").onclick = () => download(result.artifact.filename, result.artifact.content);
  refresh().then(() => {
    if (query.has("saved") && selected && result) {
      notify("已保存到控制机数据库。", false);
      history.replaceState(null, "", nodeUrl(selected.node));
    }
  });
}
