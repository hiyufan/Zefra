const $ = id => document.getElementById(id);

export function machineDialog({nodes, save}) {
  const dialog = $("ssh-dialog"), form = $("ssh-form"), fields = $("ssh-fields");
  const target = $("ssh-target"), port = $("ssh-port"), name = $("ssh-name");
  const auth = $("ssh-auth"), password = $("ssh-password"), token = $("ssh-token");
  const feedback = $("ssh-feedback"), submit = $("ssh-submit");
  let boundNode, binding, inspect, fingerprint, busy = false;
  const caption = () => inspect ? "检查连接" : "安装并接入";
  function clearChallenge() {
    fingerprint = null;
    feedback.textContent = "";
    submit.textContent = caption();
  }
  function authMode() {
    $("ssh-password-label").hidden = auth.value !== "password";
    password.required = auth.value === "password";
    if (!password.required) password.value = "";
  }
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
  dialog.addEventListener("close", () => { password.value = token.value = ""; fingerprint = null; });
  $("ssh-cancel").onclick = () => dialog.close();
  fields.oninput = clearChallenge;
  auth.onchange = authMode;
  async function open(node, savedBinding, check = false) {
    if (dialog.open) return;
    binding = savedBinding;
    boundNode = node;
    inspect = check;
    form.reset();
    $("ssh-core-label").hidden = check;
    $("ssh-core").value = savedBinding ? "" : "shoes";
    clearChallenge();
    target.value = binding ? (binding.user ? binding.user+"@" : "")+binding.host : "";
    port.value = binding?.port ?? "";
    name.value = node ?? "";
    name.readOnly = Boolean(node);
    target.readOnly = port.readOnly = check;
    $("ssh-title").textContent = check ? "检查 SSH 连接" : "SSH 接入机器";
    $("ssh-intro").textContent = check ? "登录已绑定的机器，重新读取节点工具版本和内核状态。" :
      "以 SSH 用户身份安装 Zefra 节点工具，读取主机信息并加入节点清单。";
    fields.disabled = submit.disabled = true;
    dialog.showModal();
    try {
      const response = await fetch("/ssh/options");
      if (!response.ok) throw new Error("当前控制面不支持 SSH 接入。");
      const options = await response.json();
      $("ssh-token-label").hidden = !options.operator_token;
      token.required = options.operator_token;
      target.placeholder = options.operator_token ? "deploy@10.0.0.12 或 SSH 别名" : "deploy@10.0.0.12";
      $("ssh-auth-hint").hidden = options.operator_token;
      auth.querySelector('[value="key"]').disabled = !options.operator_token;
      auth.value = options.operator_token ? (binding?.auth ?? "key") : "password";
      authMode();
      fields.disabled = submit.disabled = false;
    } catch (error) { feedback.textContent = error.message; }
  }
  form.onsubmit = async event => {
    event.preventDefault();
    if (busy) return;
    const parts = target.value.trim().split("@");
    const host = parts.pop().replace(/^\[([^\]]+)\]$/, "$1");
    const user = parts[0] ?? null;
    const node = name.value.trim() || host;
    if (parts.length > 1 || !host || (parts.length && !user)) {
      feedback.textContent = "请填写 用户@主机 或 SSH 别名。"; return;
    }
    if (!boundNode && nodes.some(n => n.node === node)) {
      feedback.textContent = "节点名已存在，请从该行接入或填写新名称。"; return;
    }
    const dest = {host,user,port:port.value ? Number(port.value) : null};
    const sameTarget = binding && binding.host === host && binding.port === dest.port && binding.user === user;
    const savedPin = !token.required && sameTarget ? binding.fingerprint : null;
    const approved = savedPin ?? fingerprint;
    const headers = {"Content-Type":"application/json"};
    if (token.value) headers.Authorization = "Bearer "+token.value;
    busy = fields.disabled = submit.disabled = $("ssh-cancel").disabled = true;
    feedback.textContent = inspect ? "正在通过 SSH 读取状态…" : "正在校验主机并检查远端安装…";
    try {
      const response = await fetch(inspect ? "/ssh/status" : "/ssh/connect", {
        method:"POST",headers,body:JSON.stringify({...dest,cores:!inspect && $("ssh-core").value ? [$("ssh-core").value] : [],fingerprint:approved,password:auth.value==="password"?password.value:null})
      });
      if (!response.ok) throw new Error(await response.text() || response.statusText);
      const reply = await response.json();
      if (reply.status === "verify_host") {
        fingerprint = reply.fingerprint;
        feedback.textContent = "首次连接，请与服务器控制台的主机指纹核对：\n"+fingerprint;
        submit.textContent = inspect ? "信任指纹并检查" : "信任指纹并安装";
        return;
      }
      await save(node, {...dest,fingerprint:token.required ? null : approved,auth:auth.value,machine:reply.machine,checkedAt:Date.now()}, boundNode == null, $("ssh-core").value);
      dialog.close();
      location.reload();
    } catch (error) { feedback.textContent = error.message; }
    finally { busy = fields.disabled = submit.disabled = $("ssh-cancel").disabled = false; }
  };
  return open;
}
