import { openQuickClient } from "./quick-client.js";
import { checkLocalPorts, endpoint, inboundName } from "./network.js";


const $ = id => document.getElementById(id);
function el(tag, text) {
  const item = document.createElement(tag);
  if (text !== undefined) item.textContent = text;
  return item;
}
function portHealth(node, port) {
  const r = node.observation;
  if (!r) return ["未采集", ""];
  if (r.driver !== node.driver || r.desired_sha256 !== node.desired_sha256 || r.disk_sha256 !== node.desired_sha256) return ["配置待核对", "attention"];
  const sample = r.listeners.find(l => l.port === port);
  if (!sample) return ["缺少端口报告", ""];
  return [sample.reachable ? "采集时可连接" : "采集时未连通", sample.reachable ? "reachable" : "attention"];
}

function drawMap(nodes, definition) {
  const byName = new Map(nodes.map(n => [n.node, n]));
  const paths = [];
  function point(node, port, title, role, address) {
    const [status, tone] = portHealth(node, port);
    return { title, role, address, status, tone, time:node.observation?.observed_at };
  }
  for (const chain of definition.chains ?? []) {
    paths.push([chain.name, chain.hops.map((h,i) => point(byName.get(h.node),h.port,h.node,
      i === 0 ? "入口" : i === chain.hops.length - 1 ? "落地" : "中转",endpoint(h.host ?? h.listen,h.port)))]);
  }
  for (const base of definition.nodes) {
    for (const inbound of base.inbounds) {
      const name = inboundName(inbound);
      const route = base.routes?.find(r => r.inbound === name);
      const target = base.outbounds?.find(o => o.tag === route?.outbound);
      paths.push([base.name+" / "+name,[
        point(byName.get(base.name),inbound.port,base.name,"入口",endpoint(inbound.listen ?? "127.0.0.1",inbound.port)),
        target ? {title:target.tag,role:"上游代理",address:endpoint(target.host,target.port),status:"未探测"}
          : {title:"直连目标",role:"出口",address:"经 "+base.name+" 访问目标",status:"按声明转发"}
      ]]);
    }
  }
  const menu = $("map-path");
  for (const [i,[name]] of paths.entries()) menu.add(new Option(name,i));
  function show() {
    const list = $("map-hops");
    list.replaceChildren();
    for (const p of paths[menu.selectedIndex][1]) {
      const box = el("li");
      const badge = el("small",p.status);
      badge.className = "health "+(p.tone ?? "");
      if (p.time) badge.textContent += " · "+new Date(p.time).toLocaleString();
      box.append(el("small",p.role),el("b",p.title),el("code",p.address),badge);
      list.append(box);
    }
  }
  menu.onchange = show;
  show();
}

function entryRow(node, inbound, selected, saved, post) {
  const tag = inboundName(inbound);
  const name = node.node+" / "+tag;
  const card = el("div");
  card.className = "client-entry";
  const choice = el("label");
  const check = el("input");
  check.type = "checkbox";
  check.checked = saved?.checked ?? selected;
  choice.append(check,el("b",name),el("small",inbound.protocol.toUpperCase()));
  const fields = el("div");
  fields.className = "entry-fields";
  function field(title,value,type) {
    const label=el("label",title), input=el("input");
    input.type=type;
    input.value=value;
    label.append(input);
    fields.append(label);
    return input;
  }
  const bound=inbound.listen ?? "127.0.0.1";
  const host=field("客户端连接地址",saved?.host ?? (["::","0.0.0.0"].includes(bound) ? "" : bound),"text");
  host.placeholder="内网 IP 或域名";
  const port=field("连接端口",saved?.port ?? inbound.port,"number");
  port.min=1;port.max=65535;
  const more=el("small");
  const tlsLabel=el("label","已配置外部 HTTPS 入口");
  const tls=el("input");tls.type="checkbox";tls.checked = saved?.tls ?? false;tlsLabel.prepend(tls);
  if (inbound.protocol==="http") fields.append(tlsLabel);
  const verification = el("output");
  verification.className = "sni-feedback";
  let revision = 0;
  async function verifyTls(){
    const id=++revision;
    verification.textContent="";
    if(!check.checked || !tls.checked || !host.value.trim() || !port.valueAsNumber) return;
    verification.textContent="正在从面板本机检查 TLS 入口…";
    try {
      const r=await post("/diagnostics/sni",{domain:host.value.trim(),port:port.valueAsNumber});
      const result=await r.text();
      if(id===revision) verification.textContent="本机："+result;
    } catch(error) {if(id===revision) verification.textContent="本机检查："+error.message;}
  }
  for(const field of [check,host,port,tls]) field.addEventListener("change",verifyTls);
  for(const field of [host,port]) field.addEventListener("input",()=>{revision++;verification.textContent="";});
  fields.append(verification);
  function sync() {
    fields.hidden=!check.checked;
    more.hidden=!check.checked;
    more.textContent = ["127.0.0.1","::1","localhost"].includes(host.value.trim())
      ? "回环地址指向客户端本机；跨机连接需填写可达入口。" : "";
  }
  check.onchange=host.oninput=sync;
  sync();
  card.append(choice,fields,more);
  $("client-entries").append(card);
  return {
    read: () => ({checked:check.checked, name, protocol:inbound.protocol, host:host.value.trim(), port:Number(port.value), tls:tls.checked}),
    select(enabled, target) {
      check.checked = enabled;
      if (target) {
        host.value = target.host;
        port.value = target.port;
        tls.checked = target.tls;
      }
      revision++;
      verification.textContent = "";
      sync();
    },
  };
}

export function clientEntrypoints(nodes, definition) {
  const result=[];
  const internal=new Set((definition.chains ?? []).flatMap(c=>c.hops.slice(1).map(h=>JSON.stringify([h.node,"chain/"+c.name]))));
  for (const node of nodes) for (const i of node.inbounds) {
    if (internal.has(JSON.stringify([node.node,inboundName(i)]))) continue;
    const key=JSON.stringify([node.node,inboundName(i),i.protocol,i.listen,i.port]);
    result.push({key,node,inbound:i});
  }
  return result;
}

export async function openWorkbench({nodes,definition,post,download,clientDraft,saveDraft}) {
  drawMap(nodes,definition);
  $("context").textContent += " · " + nodes.length + " 个节点 · " + new Set(nodes.map(n=>n.driver)).size + " 种内核 · " + nodes.filter(n=>n.observation).length + " 份报告";
  const saved=clientDraft ?? {};
  let strategy=saved.strategy ?? "backup";
  const entries=new Map();
  const choices = clientEntrypoints(nodes,definition);
  for(const {key,node,inbound} of choices) {
    entries.set(key,entryRow(node,inbound,!entries.size && !saved.entries,saved.entries?.[key],post));
  }
  const format=$("client-format");
  if (saved.format) format.value=saved.format;
  function store(){
    const values=Object.fromEntries(Array.from(entries,([key,entry])=>[key,entry.read()]));
    saveDraft({strategy,format:format.value,entries:values});
  }
  openQuickClient({choices, entries, store, post});
  $("client-entries").addEventListener("input",store);
  function policy(){
    for(const tile of document.querySelectorAll("[data-strategy]")) tile.setAttribute("aria-pressed",String(tile.dataset.strategy===strategy));
    $("client-policy").textContent=strategy==="latency" ? "客户端每 3 分钟比较所选入口的延迟。" :
      format.value==="sing-box" ? "在客户端手动选择主入口或备用入口。" : "按列表顺序优先使用可用入口。";
    $("feed-link").href="/subscriptions/"+format.value;
    $("client-message").textContent="";
  }
  for (const btn of document.querySelectorAll("[data-strategy]")) btn.onclick=()=>{
    strategy=btn.dataset.strategy;
    store();
    policy();
    $("client-panel").scrollIntoView({block:"nearest"});
  };
  format.onchange=()=>{store();policy();};
  policy();
  const enabled=await fetch("/subscriptions");
  if(enabled.ok) $("feed-link").hidden=!(await enabled.json());
  async function save(profileOnly){
    const selectedEntries=Array.from(entries.values(),entry=>entry.read()).filter(e=>e.checked);
    const profile={strategy,entries:selectedEntries.map(({checked,...entry})=>entry)};
    const selected=format.value;
    try {
      const response=await post("/clients/"+selected,profile);
      const file={mihomo:"mihomo.yaml","sing-box":"sing-box.json",shadowrocket:"shadowrocket.conf"}[selected];
      download(profileOnly?"profile.json":file,profileOnly?JSON.stringify(profile,null,2):await response.text());
      $("client-message").textContent="已导出 "+profile.entries.length+" 个入口";
    } catch(error){$("client-message").textContent=error.message;}
  }
  $("client-download").onclick=()=>save(false);
  $("profile-download").onclick=()=>save(true);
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
