(() => {
  "use strict";
  const $=id=>document.getElementById(id);
  const invoke=(...args)=>window.pbsgui.invoke(...args);
  let selected=null, busy=false, download=null, generation=0;
  const role=()=>window.pbsgui.user?.role;
  const canEdit=()=>["admin","config"].includes(role());
  const message=text=>$("services-status").textContent=text;
  function button(text,action){const b=document.createElement("button");b.type="button";b.textContent=text;b.onclick=()=>work(action);return b;}
  async function work(action){
    if(busy)return;
    busy=true;message("");
    for(const id of ["services-refresh","services-enroll-submit","service-config-save"])$(id).disabled=true;
    try{await action();}catch(e){message(e?.message||String(e));}
    finally{busy=false;for(const id of ["services-refresh","services-enroll-submit","service-config-save"])$(id).disabled=false;}
  }
  function render(view){
    $("services-controller").textContent=`Controller relay: ${view.bind}:${view.port} — ${view.listening?"listening":"starts when the first service is enrolled"}. SQL hosts connect outbound using pinned TLS.`;
    const hostname=String(location.hostname||"").replace(/^\[|\]$/g,"");
    if(!$("services-address").value&&window.pbsgui.web&&hostname&&!['localhost','127.0.0.1','::1'].includes(hostname))$("services-address").value=`${hostname.includes(":")?`[${hostname}]`:hostname}:${view.port}`;
    const version=String(view.build||"").split(" ")[0];
    const link=$("services-installer");
    if(/^\d+\.\d+\.\d+-cormier-core\.\d+$/.test(version)){
      link.href=`https://github.com/Cormier-Solutions-LLC/pbsgui/releases/download/v${version}/pbsgui-service_${version}_x64-setup.exe`;
      link.classList.remove("hidden");
    }
    $("services-enroll").classList.toggle("hidden",role()!=="admin");
    const list=$("services-list");list.replaceChildren();
    if(!view.agents.length){list.textContent="No SQL-host services enrolled yet.";return;}
    for(const agent of view.agents){
      const row=document.createElement("div");row.className="job-row";
      const title=document.createElement("div");title.className="job-main";
      title.textContent=`${agent.name} — ${agent.connected?"Connected":"Offline"}${agent.host?` · ${agent.host}`:""}${agent.version?` · ${agent.version}`:""}${agent.managed?"":" · legacy relay"}`;
      row.append(title);
      const configure=button(canEdit()?"Configure":"View setup",()=>open(agent.name));
      configure.disabled=!agent.connected||!agent.managed;row.append(configure);
      if(role()==="admin")row.append(button("Unlink",async()=>{
        if(!window.confirm(`Revoke ${agent.name}'s controller access? This does not uninstall its service or delete staged backups.`))return;
        const result=await invoke("remove_backup_service",{name:agent.name});
        render(result.setup);message(result.message);
      }));
      list.append(row);
    }
  }
  async function open(name){
    const revision=++generation;
    const setup=await invoke("get_backup_service_config",{name});
    if(revision!==generation)return;
    selected=name;
    $("service-config-title").textContent=`SQL-host configuration: ${name}`;
    $("service-config-root").textContent=setup.staging_root;
    const writers=$("service-config-writers");writers.replaceChildren();
    const seen=new Set();
    for(const service of setup.sql_services){
      const normalized=service.account.toLowerCase();if(seen.has(normalized))continue;seen.add(normalized);
      const label=document.createElement("label"),input=document.createElement("input");
      input.type="checkbox";input.value=service.account;input.name="service-writer";input.disabled=!canEdit();
      input.checked=setup.writer_identities.some(w=>w.toLowerCase()===normalized);
      label.append(input,document.createTextNode(` ${service.account} (${service.name})`));writers.append(label);
    }
    if(!seen.size)writers.textContent="No SQL Database Engine services were detected on this host.";
    $("service-config-save").classList.toggle("hidden",!canEdit());
    $("service-config").classList.remove("hidden");
  }
  async function load(){await work(async()=>render(await invoke("get_backup_service_setup")));}
  $("services-refresh").onclick=load;
  $("services-enroll").onsubmit=event=>{
    event.preventDefault();return work(async()=>{
      if(role()!=="admin")throw new Error("Admin credentials are required to enroll a service.");
      if(window.pbsgui.web&&location.protocol!=="https:")throw new Error("Enable TLS in Settings and open PBSGui over HTTPS before creating a service enrollment.");
      if(!$("services-confirm").checked)throw new Error("Confirm this service enrollment first.");
      const enrollmentGeneration=generation;
      const result=await invoke("enroll_backup_service",{name:$("services-name").value.trim(),controller:$("services-address").value.trim(),confirmed:true});
      if(enrollmentGeneration!==generation||role()!=="admin")return;
      if(download)URL.revokeObjectURL(download);
      download=URL.createObjectURL(new Blob([JSON.stringify(result.enrollment,null,2)],{type:"application/json"}));
      const link=document.createElement("a");link.href=download;link.download=`${result.enrollment.agent_name}-enrollment.json`;link.textContent="Download private enrollment file";
      $("services-download").replaceChildren(link);
      $("services-confirm").checked=false;
      render(result.setup);
      message("Install the service-only package on the SQL host and select this enrollment file. Keep it private and delete the downloaded file after successful pairing. Allow the relay port inbound on the controller from SQL hosts; the installer does not change unrelated firewall rules.");
    });
  };
  $("service-config").onsubmit=event=>{
    event.preventDefault();return work(async()=>{
      if(!selected||!canEdit())throw new Error("Config or Admin credentials are required.");
      const writerIdentities=Array.from($("service-config-writers").querySelectorAll("input:checked")).map(i=>i.value);
      if(!writerIdentities.length)throw new Error("Select the SQL service identities allowed to write.");
      const name=selected, savingGeneration=generation;
      await invoke("configure_backup_service",{name,writerIdentities});
      if(savingGeneration!==generation||selected!==name)return;
      await open(name);message("Staging configured on the SQL host. Bind its SQL connection to this service, select databases and configure backup jobs in PBSGui.");
    });
  };
  $("service-config-close").onclick=()=>{$("service-config").classList.add("hidden");selected=null;generation++;};
  window.addEventListener("pbsgui-signed-in",()=>{generation++;selected=null;$("service-config").classList.add("hidden");$("services-download").replaceChildren();if(download){URL.revokeObjectURL(download);download=null;}});
  async function choose(current){
    const setup=await invoke("get_backup_service_setup");
    return new Promise(resolve=>{
      const overlay=document.createElement("div");overlay.className="modal-overlay";
      const form=document.createElement("form");form.className="modal";
      const title=document.createElement("h2");title.textContent="Backup service for this SQL connection";
      const label=document.createElement("label");label.textContent="SQL-host service";
      const select=document.createElement("select");
      const direct=document.createElement("option");direct.value="";direct.textContent="No service — direct / agent-free connection";select.append(direct);
      for(const agent of setup.agents){const opt=document.createElement("option");opt.value=agent.name;opt.textContent=`${agent.name} — ${agent.connected?"connected":"offline"}${agent.host?` (${agent.host})`:""}`;select.append(opt);}
      select.value=current||"";label.append(select);
      const help=document.createElement("p");help.textContent="Enroll SQL-host services in Backup Services. SQL credentials stay on this management host. Existing agent-free staging settings are preserved.";
      const accept=document.createElement("button");accept.type="submit";accept.className="primary";accept.textContent="Use selected service";
      const cancel=document.createElement("button");cancel.type="button";cancel.textContent="Cancel";
      const close=value=>{overlay.remove();resolve(value);};
      cancel.onclick=()=>close(undefined);form.onsubmit=e=>{e.preventDefault();close(select.value||null);};
      form.append(title,label,help,accept,cancel);overlay.append(form);document.body.append(overlay);select.focus();
    });
  }
  window.BackupServices={load,choose};
})();
