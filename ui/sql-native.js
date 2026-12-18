// Native backup staging and scoped credential setup, shared by web and desktop.
(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const invoke = (...args) => window.pbsgui.invoke(...args);
  const native = !!window.__TAURI__?.core;
  let replicas = [], preview = null, revision = 0, savedId = null;
  const section = document.createElement("fieldset");
  section.id = "sql-native";
  section.innerHTML = `<legend>Native SQL backup setup</legend>
    <p>Backups use a protected staging folder. For agent-free Always On, SQL replicas write to a UNC share on this engine host. Replica endpoints belong to this connection.</p>
    <label><input id="sqln-enabled" type="checkbox"> Configure native backup staging</label>
    <div id="sqln-fields" class="hidden">
      <label>SQL-visible staging folder<input id="sqln-sqlpath" placeholder="\\\\DB01\\PBSGuiSqlStaging$"></label>
      <label>Engine-readable local folder<input id="sqln-readpath" placeholder="C:\\PBSGuiSqlStaging"></label>
      <label>Windows accounts allowed to write staging files (one per line)<textarea id="sqln-writers" placeholder="DOMAIN\\SqlServiceAccount"></textarea></label>
      <p>Use the Windows account running the SQL Database Engine service, not the SQL backup login. For remote UNC access, virtual service accounts use DOMAIN\\HOSTNAME$. Managed service accounts can be selected in Backup Services.</p>
      <p>Remote virtual service accounts use the SQL host computer account on the share. Use the actual domain SQL service account when one is configured.</p>
      <label>Backup databases (one per line)<textarea id="sqln-databases"></textarea></label>
      <label><input id="sqln-log" type="checkbox"> Grant transaction-log backup capability</label>
      <label><input id="sqln-follow" type="checkbox" checked> Follow the current Always On primary / eligible backup replica</label>
      <div id="sqln-replicas"></div>
      <button id="sqln-add-replica" type="button">Add replica endpoint</button>
      <button id="sqln-readiness" type="button">Check saved backup readiness</button>
      <button id="sqln-pending" type="button">Show pending uploads</button>
      <details><summary>Create required credentials</summary>
        <p>Create a new database-scoped backup account. Existing accounts are never overwritten or adopted. Provisioning credentials are temporary.</p>
        <label><input id="sqln-repair" type="checkbox"> Repair metadata helpers for existing backup accounts (preserve logins and passwords)</label>
        <label>New backup login<input id="sqln-login" value="pbsBackupUser"></label>
        <label>Runtime account type<select id="sqln-runtime"><option value="sql_login">Generate a SQL login and password (mixed mode)</option><option value="windows_account">Map an existing dedicated Windows account</option></select></label>
        <label id="sqln-runtime-label" class="hidden">Existing Windows account<input id="sqln-windows" placeholder="DOMAIN\\pbsBackupUser">Runtime password<input id="sqln-runtime-pass" type="password" autocomplete="off"></label>
        <label>Provision as<select id="sqln-admin-kind"><option value="sql_login">Temporary SQL administrator</option><option value="windows_account">Temporary Windows administrator</option></select></label>
        <label id="sqln-admin-label">Temporary administrator username<input id="sqln-admin-user" autocomplete="off">Temporary administrator password<input id="sqln-admin-pass" type="password" autocomplete="off"></label>
        <button id="sqln-load" type="button">Read identity and databases</button>
        <div id="sqln-dbchoices"></div>
        <button id="sqln-preview" type="button">Preview credential creation and grants</button>
        <p>Discovered replicas prompt you to add the endpoint and trust its displayed certificate. Accepting reruns the preview automatically.</p>
        <label><input id="sqln-confirm" type="checkbox"> I reviewed the SQL grants, replica endpoints and staging permissions. Apply these changes.</label>
        <button id="sqln-apply" type="button" disabled>Create required credentials</button>
        <p id="sqln-status" role="status" aria-live="polite"></p>
        <button id="sqln-clear" type="button">Clear temporary credentials</button>
      </details>
      <pre id="sqln-output" role="status" style="white-space:pre-wrap"></pre>
    </div>`;
  $("sqlc-form").insertBefore(section, $("sqlc-checks"));
  if (native) {
    const opt = new Option("Current Windows user (invoking desktop user)", "integrated");
    $("sqln-admin-kind").prepend(opt); $("sqln-admin-kind").value = "integrated";
  }
  const lines = id => $(id).value.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
  const output = value => { $("sqln-output").textContent = typeof value === "string" ? value : JSON.stringify(value, null, 2); };
  function invalidate() { revision++; preview = null; $("sqln-confirm").checked = false; $("sqln-confirm").disabled = true; $("sqln-apply").disabled = true; $("sqln-status").textContent = "Preview credential creation and grants before confirming this account."; }
  function previewStatus(view, discover) {
    const reasons = [];
    const repair = $("sqln-repair").checked;
    if (discover) reasons.push("Choose the backup databases, then click Preview credential creation and grants.");
    else if (!view.databases?.length) reasons.push("Select at least one backup database, then preview again.");
    for (const target of view.targets || []) {
      const server = target.server;
      if (!repair && target.login_exists) reasons.push(`${server}: login ${view.login_name || "with this name"} already exists. Choose a new, unused backup login name; existing accounts are never overwritten.`);
      if (!target.can_provision) reasons.push(`${server}: the temporary provisioning identity lacks CONTROL SERVER. Use a temporary administrator with the required provisioning permissions.`);
      if (!repair && !target.mixed_mode && $("sqln-runtime").value === "sql_login") reasons.push(`${server}: SQL logins are unavailable in Windows-only mode. Select an existing dedicated Windows account.`);
      for (const db of target.databases || []) {
        if (repair) continue;
        if (db.is_secondary === true) continue;
        if (db.writable === false) reasons.push(`${server}: ${db.database} is unavailable or read-only. Database grants require its writable primary.`);
        else if (!db.can_grant) reasons.push(`${server}: the temporary provisioning identity lacks CONTROL on ${db.database}. Use an administrator with permission on that database.`);
      }
    }
    if (!repair && view.databases_without_writable_primary?.length) reasons.push(`No approved writable primary was found for ${view.databases_without_writable_primary.join(", ")}. Add and review the current primary endpoint, then preview again.`);
    if (view.unreviewed_replicas?.length) reasons.push(`Discovered replicas (${view.unreviewed_replicas.map(r => r.server).join(", ")}) still need approval. Preview again to add and trust them when prompted.`);
    if (view.can_apply === true && !discover) return repair ? "Preview passed. Confirm the reviewed metadata repair; existing backup accounts and passwords will be preserved." : "Preview passed. Tick the review confirmation above to enable Create required credentials.";
    return `Creation is blocked. ${reasons.join(" ") || "The preview did not approve creation. Review the preview details below and preview again after resolving the reported requirements."}`;
  }
  function temporary() {
    const kind = $("sqln-admin-kind").value;
    if (kind === "integrated") return {auth:{kind},password:null};
    if (!native && location.protocol !== "https:") throw new Error("Enable TLS in Settings before sending SQL provisioning credentials from the browser.");
    const username = $("sqln-admin-user").value.trim(), password = $("sqln-admin-pass").value;
    if (!username || !password) throw new Error("Enter temporary provisioning credentials. They will not be saved.");
    return {auth:{kind,username},password};
  }
  function fields() {
    const staging = $("sqln-enabled").checked ? {
      sql_path:$("sqln-sqlpath").value.trim(), read_path:$("sqln-readpath").value.trim(),
      databases:lines("sqln-databases"), log_backups:$("sqln-log").checked,
      follow_primary:$("sqln-follow").checked, writer_identities:lines("sqln-writers"),
    } : null;
    return {staging,replicas:replicas.map(({server,port,trust_server_certificate,relay_agent}) => ({server,port,trust_server_certificate,relay_agent:relay_agent||null}))};
  }
  function plan(discover = false) {
    const connection = gatherSqlConnForm(true).connection;
    if (!connection.staging) throw new Error("Enable native staging and enter both paths first.");
    const windows = $("sqln-runtime").value === "windows_account";
    return {connection,repair_metadata:$("sqln-repair").checked,login_name:$("sqln-login").value.trim() || "pbsBackupUser",databases:discover?[]:connection.staging.databases,
      log_backups:connection.staging.log_backups,windows_account:windows?$("sqln-windows").value.trim():null,
      windows_password:windows?$("sqln-runtime-pass").value:null,windows_integrated:false};
  }
  function renderReplicas() {
    const list = $("sqln-replicas"); list.replaceChildren();
    replicas.forEach((replica,index) => {
      const panel = document.createElement("fieldset");
      const legend = document.createElement("legend"); legend.textContent = `Replica ${index+1}`; panel.append(legend);
      for (const [name,key,type] of [["Server","server","text"],["Port","port","number"],["Relay agent (optional; blank for UNC)","relay_agent","text"]]) {
        const label=document.createElement("label"),input=document.createElement("input");label.textContent=name;input.type=type;input.value=replica[key]??"";
        if(type==="number"){input.min="1";input.max="65535";}
        input.oninput=()=>{replica[key]=type==="number"?(input.value?Number(input.value):null):input.value.trim();replica.trust_server_certificate=null;invalidate();};label.append(input);panel.append(label);
      }
      const cert=document.createElement("pre");cert.style.whiteSpace="pre-wrap";cert.textContent=replica.trust_server_certificate?`Accepted SHA-256: ${replica.trust_server_certificate.sha256}`:"Using normal certificate validation. Preview to accept a self-signed/invalid certificate.";
      const button=document.createElement("button");button.type="button";button.textContent="Preview certificate";
      button.onclick=async()=>{const server=replica.server,port=replica.port;try{
        const value=await invoke("preview_sql_certificate",{server,port});
        if(server!==replica.server||port!==replica.port)return;
        cert.textContent=JSON.stringify(value,null,2);
        const accept=document.createElement("button");accept.type="button";accept.textContent="Accept this exact certificate";
        accept.onclick=()=>{if(server!==replica.server||port!==replica.port)return;replica.trust_server_certificate={sha256:value.sha256};invalidate();renderReplicas();};panel.append(accept);
      }catch(e){cert.textContent=String(e);}};
      const remove=document.createElement("button");remove.type="button";remove.textContent="Remove endpoint";remove.onclick=()=>{replicas.splice(index,1);invalidate();renderReplicas();};panel.append(button,remove,cert);list.append(panel);
    });
  }
  async function work(task) { try {await task();} catch(e) {output(String(e));} }
  async function review(discover, prompted = new Set()) {
    invalidate(); const generation=revision;
    $("sqln-status").textContent="Checking provisioning requirements…";
    output("Reading SQL identity and effective provisioning permissions…");
    let view,reviewedPlan;
    try { reviewedPlan=plan(discover); view=await invoke("sql_provision_preview",{plan:reviewedPlan,provision:temporary()}); }
    catch(e) { if(generation===revision)$("sqln-status").textContent="Preview failed. Resolve the error below, then preview again."; throw e; }
    if(generation!==revision)return;
    for(const found of view.unreviewed_replicas||[]) {
      const server=found.server,port=found.port??1433,key=`${server.toLowerCase()}:${port}`;
      if(prompted.has(key)||replicas.some(r=>r.server.toLowerCase()===server.toLowerCase()))continue;
      prompted.add(key);
      if(window.pbsgui.ignoreCertificateErrors) {
        if(window.confirm(`Discovered SQL replica ${server}:${port}. Add this endpoint to the connection? Global certificate verification is disabled.`)) {
          replicas.push({...found,port,trust_server_certificate:null});invalidate();renderReplicas();return review(discover,prompted);
        }
        continue;
      }
      let certificate;
      $("sqln-status").textContent=`Reading the certificate for discovered replica ${server}:${port}…`;
      try { certificate=await invoke("preview_sql_certificate",{server,port}); }
      catch(e) { if(generation!==revision)return; $("sqln-status").textContent=`Could not read the certificate for ${server}:${port}. Check its port and connectivity, or add the endpoint manually, then preview again.`; throw e; }
      if(generation!==revision)return;
      if(!/^[a-f0-9]{64}$/i.test(certificate.sha256))throw new Error(`No valid certificate fingerprint was returned for ${server}:${port}.`);
      if(window.confirm(`Discovered SQL replica ${server}:${port}.\n\nSubject: ${certificate.subject}\nIssuer: ${certificate.issuer}\nValid from: ${certificate.not_before}\nValid until: ${certificate.not_after}\nSHA-256: ${certificate.sha256}\n\nAdd this replica to this connection and trust this exact certificate?`)) {
        replicas.push({...found,port,trust_server_certificate:{sha256:certificate.sha256}});
        invalidate();renderReplicas();
        return review(discover,prompted);
      }
    }
    renderReplicas();
    if(discover){
      const selected=new Set(lines("sqln-databases")); const area=$("sqln-dbchoices");area.replaceChildren();
      for(const db of view.available_databases||[]){const label=document.createElement("label"),input=document.createElement("input");input.type="checkbox";input.checked=selected.has(db);input.onchange=()=>{const values=new Set(lines("sqln-databases"));input.checked?values.add(db):values.delete(db);$("sqln-databases").value=[...values].join("\n");invalidate();};label.append(input,document.createTextNode(db));area.append(label);}
    }
    output(view); preview=view.can_apply===true&&!discover?{token:view.preview_token,plan:reviewedPlan,revision}:null;
    $("sqln-confirm").disabled=!preview;
    $("sqln-status").textContent=previewStatus(view,discover);
  }
  section.addEventListener("input", event=>{if(event.target.id!=="sqln-confirm")invalidate();});
  for(const id of ["sqlc-server","sqlc-port","sqlc-name","sqlc-trust"])$(id).addEventListener("input",invalidate);
  $("sqln-enabled").onchange=()=>$("sqln-fields").classList.toggle("hidden",!$("sqln-enabled").checked);
  $("sqln-runtime").onchange=()=>$("sqln-runtime-label").classList.toggle("hidden",$("sqln-runtime").value!=="windows_account");
  $("sqln-admin-kind").onchange=()=>$("sqln-admin-label").classList.toggle("hidden",$("sqln-admin-kind").value==="integrated");
  $("sqln-admin-kind").onchange();
  $("sqln-add-replica").onclick=()=>{replicas.push({server:"",port:1433,trust_server_certificate:null});invalidate();renderReplicas();};
  $("sqln-load").onclick=()=>work(()=>review(true));
  $("sqln-preview").onclick=()=>work(()=>review(false));
  $("sqln-repair").onchange=()=>{invalidate();$("sqln-apply").textContent=$("sqln-repair").checked?"Repair metadata helpers":"Create required credentials";};
  $("sqln-confirm").onchange=()=>{
    $("sqln-apply").disabled=!$("sqln-confirm").checked||!preview;
    if(preview)$("sqln-status").textContent=$("sqln-repair").checked?"Ready to repair the reviewed metadata helpers. Existing backup accounts and passwords will be preserved.":$("sqln-confirm").checked?"Ready to create the reviewed account. Click Create required credentials.":"Preview passed. Tick the review confirmation above to enable Create required credentials.";
  };
  function clear(){invalidate();for(const id of ["sqln-admin-pass","sqln-runtime-pass"])$(id).value="";}
  $("sqln-clear").onclick=()=>{clear();output("Temporary credentials cleared.");};
  $("sqln-apply").onclick=()=>work(async()=>{
    if(!preview||preview.revision!==revision||!$("sqln-confirm").checked)throw new Error("Preview again and confirm the changes.");
    $("sqln-apply").disabled=true;
    try{
      const result=await invoke("sql_provision_apply",{plan:preview.plan,provision:temporary(),previewToken:preview.token,confirmed:true});
      clear();if(result.connection){openSqlConnForm(result.connection);await loadSqlConnections();}output(typeof result==="string"?result:result.message);
    }finally{clear();}
  });
  $("sqln-readiness").onclick=()=>work(async()=>{if(!savedId)throw new Error("Save this connection first.");output(await invoke("check_sql_backup",{connectionId:savedId,databases:lines("sqln-databases")}));});
  $("sqln-pending").onclick=()=>work(async()=>output(await invoke("list_sql_pending")));
  window.SqlNative={fields,clear,open(connection){clear();savedId=connection?.id||null;const stage=connection?.staging;
    $("sqln-enabled").checked=!!stage;$("sqln-fields").classList.toggle("hidden",!stage);
    for(const [id,key] of [["sqln-sqlpath","sql_path"],["sqln-readpath","read_path"]])$(id).value=stage?.[key]||"";
    $("sqln-writers").value=(stage?.writer_identities||[]).join("\n");$("sqln-databases").value=(stage?.databases||[]).join("\n");
    $("sqln-log").checked=!!stage?.log_backups;$("sqln-follow").checked=stage?.follow_primary??true;
    replicas=structuredClone(connection?.replicas||[]);renderReplicas();output("");$("sqln-dbchoices").replaceChildren();
    if(!stage&&connection?.relay_agent){const opened=revision;
      invoke("get_backup_service_config",{name:connection.relay_agent}).then(setup=>{
        if(revision!==opened||$("sqln-sqlpath").value||$("sqln-readpath").value)return;
        $("sqln-enabled").checked=true;$("sqln-fields").classList.remove("hidden");
        $("sqln-sqlpath").value=setup.staging_root;$("sqln-readpath").value=setup.staging_root;
        $("sqln-writers").value=(setup.writer_identities||[]).join("\n");
        output("Using the approved SQL-host service staging folder. Select databases below. Existing agent-free/UNC settings are never overwritten.");
      }).catch(()=>{});
    }
  }};
})();
