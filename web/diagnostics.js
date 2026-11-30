import { checkLocalPorts } from "./network.js";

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

export function openDiagnostics(nodes, post) {
  openDomainBenchmark(post);
  const picker=$("port-node");
  for(const node of nodes) picker.add(new Option(node.node,node.node));
  picker.onchange=()=>{$("port-results").textContent="";};
  $("check-ports").onclick=async()=>{
    const node=nodes[picker.selectedIndex];
    picker.disabled=$("check-ports").disabled=true;
    try {
      $("port-results").textContent=await checkLocalPorts(node,post);
    } catch(error){$("port-results").textContent=error.message;}
    finally {picker.disabled=$("check-ports").disabled=false;}
  };
  $("sni-form").onsubmit=async event=>{
    event.preventDefault();
    const form=event.currentTarget;form.inert=true;
    $("sni-result").textContent="正在验证…";
    try { $("sni-result").textContent=await (await post("/diagnostics/sni",{domain:$("sni-name").value.trim(),port:Number($("sni-port").value)})).text(); }
    catch(error){ $("sni-result").textContent=error.message; }
    finally {form.inert=false;}
  };
}
