// Admin-only portable recovery, shared by browser and desktop.
(()=>{
  "use strict";
  const el=id=>document.getElementById(id),invoke=(...args)=>window.pbsgui.invoke(...args);
  let reviewed=null,download=null;
  const panel=document.createElement("div");panel.id="configuration-panel";panel.className="settings-panel hidden";
  panel.innerHTML=`<h2>Application configuration backup</h2>
    <p>Download settings, jobs, connections, saved certificate trust, credentials and backup encryption keys in an encrypted recovery file. For scheduled copies to PBS, create a job with source <strong>PBSGui application configuration</strong>.</p>
    <form id="configuration-export"><label>Recovery password<input id="configuration-password" type="password" minlength="12" maxlength="256" required autocomplete="new-password"></label><label>Confirm recovery password<input id="configuration-confirm" type="password" required autocomplete="new-password"></label><button type="submit">Download encrypted configuration backup</button></form>
    <p id="configuration-download"></p>
    <p>Keep the recovery password outside PBSGui. This file can recover credentials on another installation. Pending SQL operations and one-use admin tokens are excluded.</p>
    <h3>Restore application configuration</h3>
    <form id="configuration-import"><label>Encrypted recovery file<input id="configuration-file" type="file" accept=".pbsgui" required></label><label>Recovery password<input id="configuration-restore-password" type="password" required autocomplete="off"></label><button type="submit">Preview configuration restore</button></form>
    <pre id="configuration-preview" style="white-space:pre-wrap"></pre>
    <label><input id="configuration-resume" type="checkbox"> Resume the backup's original schedules. Leave unchecked to restore jobs as manual restore points.</label>
    <label><input id="configuration-restore-confirm" type="checkbox"> Replace this installation's configuration and credentials when the engine restarts.</label>
    <button id="configuration-restore" type="button" disabled>Stage configuration restore</button>
    <p id="configuration-status" role="status"></p>`;
  function admin(){if(window.pbsgui.user?.role!=="admin")throw new Error("Admin role required for application configuration backups.");}
  function clearReview(){reviewed=null;el("configuration-restore").disabled=true;el("configuration-restore-confirm").checked=false;}
  window.addEventListener("DOMContentLoaded",()=>{
    el("settings-view").append(panel);
    const permissions=()=>panel.classList.toggle("hidden",window.pbsgui.user?.role!=="admin");
    window.pbsgui.ready.then(permissions);window.addEventListener("pbsgui-signed-in",()=>{clearReview();if(download){URL.revokeObjectURL(download);download=null;}el("configuration-download").replaceChildren();permissions();});
    el("configuration-export").onsubmit=async event=>{
      event.preventDefault();
      try{
        admin();const user=window.pbsgui.user,password=el("configuration-password").value;
        if(password!==el("configuration-confirm").value)throw new Error("Recovery passwords do not match.");
        el("configuration-status").textContent="Encrypting configuration backup…";
        const result=await invoke("backup_configuration",{password});
        if(window.pbsgui.user!==user)throw new Error("Sign-in changed; request a new backup.");
        if(download)URL.revokeObjectURL(download);
        download=URL.createObjectURL(new Blob([result.data],{type:"application/octet-stream"}));
        const link=document.createElement("a");link.href=download;link.download=result.filename;link.textContent="Download encrypted configuration backup";el("configuration-download").replaceChildren(link);link.click();
        el("configuration-status").textContent="Encrypted configuration backup downloaded. Keep its recovery password separately.";
      }catch(error){el("configuration-status").textContent=String(error);}
      finally{el("configuration-password").value="";el("configuration-confirm").value="";}
    };
    el("configuration-import").onsubmit=async event=>{
      event.preventDefault();clearReview();
      try{
        admin();const user=window.pbsgui.user,file=el("configuration-file").files?.[0];
        if(!file||file.size>24*1024*1024)throw new Error("Choose an encrypted configuration file no larger than 24 MiB.");
        const data=await file.text(),password=el("configuration-restore-password").value;
        const view=await invoke("inspect_configuration_backup",{data,password});
        if(window.pbsgui.user!==user)throw new Error("Sign-in changed; preview again.");
        reviewed={data,user};el("configuration-preview").textContent=JSON.stringify(view,null,2);
        el("configuration-status").textContent="Review the backup, select whether to resume schedules, then confirm restoration.";
      }catch(error){el("configuration-status").textContent=String(error);el("configuration-restore-password").value="";}
    };
    for(const id of ["configuration-file","configuration-restore-password"])el(id).addEventListener("input",clearReview);
    el("configuration-restore-confirm").onchange=()=>el("configuration-restore").disabled=!reviewed||!el("configuration-restore-confirm").checked;
    el("configuration-restore").onclick=async()=>{
      try{
        admin();if(!reviewed||reviewed.user!==window.pbsgui.user||!el("configuration-restore-confirm").checked)throw new Error("Preview and confirm restoration first.");
        el("configuration-restore").disabled=true;
        const message=await invoke("restore_configuration",{data:reviewed.data,password:el("configuration-restore-password").value,confirmed:true,resumeSchedules:el("configuration-resume").checked});
        el("configuration-status").textContent=message+" Run in elevated PowerShell: Restart-Service pbsgui-engine; Restart-Service pbsgui-web. Sign in using the restored credentials.";
      }catch(error){el("configuration-status").textContent=String(error);}
      finally{clearReview();el("configuration-restore-password").value="";el("configuration-file").value="";}
    };
  });
})();
