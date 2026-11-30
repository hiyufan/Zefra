import { inboundName } from "./network.js";

const $ = id => document.getElementById(id);

function openDomainBenchmark(post) {
  const test = $("domain-test"), copy = $("domain-copy");
  const status = $("domain-status"), rows = $("domain-rows");
  let recommended;
  test.onclick = async () => {
    test.disabled = true;
    copy.hidden = $("domain-table").hidden = true;
    rows.replaceChildren();
    status.textContent = "正在从控制机分轮测试，单次连接最多等待 4 秒…";
    try {
      const report = await (await post("/workspace/sni-benchmark", {})).json();
      recommended = report.recommended;
      for (const result of report.results) {
        const row = rows.insertRow();
        row.insertCell().textContent = result.domain;
        if (result.error) {
          const cell = row.insertCell();
          cell.colSpan = 3;
          cell.textContent = result.error;
        } else {
          row.insertCell().textContent = result.median_ms.toFixed(1) + " ms";
          row.insertCell().textContent = result.spread_ms.toFixed(1) + " ms";
          row.insertCell().textContent = result.http_version;
        }
      }
      $("domain-table").hidden = false;
      copy.hidden = !recommended;
      const passed = report.results.filter(result => result.median_ms !== null).length;
      status.textContent = `${report.results.length} 个域名中有 ${passed} 个通过三轮验证。`
        + (recommended ? "本次最低延迟：" + recommended : "本次无推荐域名。");
    } catch (error) { status.textContent = error.message; }
    finally { test.disabled = false; }
  };
  copy.onclick = async () => {
    try {
      await navigator.clipboard.writeText(recommended);
      status.textContent = "已复制 " + recommended;
    } catch { status.textContent = "请手动复制：" + recommended; }
  };
}

export function openQuickClient({choices, entries, store, post}) {
  openDomainBenchmark(post);
  const form = $("quick-client-form");
  const protocol = $("quick-protocol"), inbound = $("quick-inbound");
  const host = $("quick-host"), port = $("quick-port");
  const rank = $("quick-rank"), results = $("quick-result"), apply = $("quick-apply");
  const status = $("quick-status");
  let generation = 0;
  let measuredPort;

  const active = choices.find(choice => entries.get(choice.key).read().checked) ?? choices[0];
  if (active) {
    const entry = entries.get(active.key).read();
    protocol.value = entry.tls ? "https" : entry.protocol;
  }

  function clearComparison() {
    generation++;
    results.replaceChildren();
    $("quick-picks").hidden = true;
    rank.disabled = !inbound.value;
    status.textContent = "";
  }
  function selectInbound() {
    clearComparison();
    const entry = entries.get(inbound.value)?.read();
    const https = protocol.value === "https";
    $("quick-https").hidden = !https || !entry;
    host.placeholder = https ? "证书对应的域名" : "域名或 IP";
    host.disabled = port.disabled = apply.disabled = !entry;
    const choice = choices.find(item => item.key === inbound.value);
    host.value = entry?.host ?? "";
    if (https && (/^[0-9.]+$/.test(host.value) || host.value.includes(":"))) host.value = "";
    if (!entry) port.value = "";
    else if (https === entry.tls) port.value = entry.port;
    else port.value = https ? 443 : choice.inbound.port;
    if (!entry) status.textContent = "清单中没有此协议的客户端入站，可在「入站」中添加。";
  }
  function selectProtocol() {
    const type = protocol.value === "https" ? "http" : protocol.value;
    inbound.replaceChildren();
    for (const {key, node, inbound: item} of choices.filter(c => c.inbound.protocol === type)) {
      inbound.add(new Option(node.node + " / " + inboundName(item), key));
    }
    const selected = Array.from(inbound.options).find(option => entries.get(option.value).read().checked);
    if (selected) inbound.value = selected.value;
    inbound.disabled = !inbound.length;
    selectInbound();
  }
  protocol.onchange = selectProtocol;
  inbound.onchange = selectInbound;
  host.oninput = port.oninput = clearComparison;
  function useResult() {
    host.value = results.value;
    port.value = measuredPort;
  }
  results.onchange = useResult;
  rank.onclick = async () => {
    clearComparison();
    const run = generation;
    const choice = choices.find(item => item.key === inbound.value);
    rank.disabled = true;
    status.textContent = "正在分轮检查候选域名，每次连接最多等待 4 秒…";
    try {
      const response = await post("/workspace/https-rank", {node:choice.node.node, inbound:inboundName(choice.inbound)});
      const data = await response.json();
      if (run !== generation) return;
      measuredPort = data.port;
      for (const result of data.results) {
        const passed = result.median_ms !== null;
        const detail = passed ? result.median_ms.toFixed(1) + " ms" : result.error;
        const option = new Option(result.domain + " · " + detail, result.domain);
        option.disabled = !passed;
        results.add(option);
      }
      $("quick-picks").hidden = false;
      const best = data.results.find(result => result.median_ms !== null);
      if (best) {
        results.value = best.domain;
        useResult();
        status.textContent = "已选中本次建连耗时最低的域名，确认后应用。";
      } else {
        results.selectedIndex = 0;
        status.textContent = "没有域名完成三次验证。可展开结果查看原因，或手填已有 HTTPS 入口。";
      }
    } catch (error) {
      if (run === generation) status.textContent = error.message;
    } finally {
      if (run === generation) rank.disabled = false;
    }
  };
  form.onsubmit = async event => {
    event.preventDefault();
    const key = inbound.value;
    const {name, protocol:type} = entries.get(key).read();
    const target = {host:host.value.trim(), port:port.valueAsNumber, tls:protocol.value === "https"};
    // A later measurement must not replace a manually applied target.
    generation++;
    form.inert = true;
    try {
      await post("/clients/" + $("client-format").value, {
        strategy:"backup", entries:[{name, protocol:type, ...target}],
      });
      for (const [entryKey, row] of entries) row.select(entryKey === key, entryKey === key ? target : null);
      store();
      status.textContent = "已选用 " + name + "，可下载客户端配置。";
    } catch (error) { status.textContent = error.message; }
    finally { form.inert = false; rank.disabled = false; }
  };
  selectProtocol();
}
