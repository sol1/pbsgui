// Local account controls shared by the browser and desktop transports.
(function(){
 "use strict";
 const el=id=>document.getElementById(id);
 let proxmox=false,pin=null,joinChallenge=null;
 function permissions(){
  const user=window.pbsgui.user;if(!user)return;
  const admin=user.role==="admin",config=admin||user.role==="config";
  el("app-user").textContent=`${user.username} (${user.role.replace("_"," ")})`;
  el("app-users").classList.toggle("hidden",!admin);el("app-password").classList.toggle("hidden",user.username.includes("@"));
  for(const button of document.querySelectorAll("[data-job-run], #restore-all, #restore-selected"))button.disabled=!admin;
  for(const button of document.querySelectorAll(".job-actions button"))button.disabled=button.dataset.jobRun?!admin:!config;
  el("new-job").disabled=!config;
  for(const selector of ["#pbs-form","#sqlc-form","#notify-form","#metrics-form","#settings-form","#settings-cert-form"]){
   for(const control of document.querySelectorAll(`${selector} input, ${selector} select, ${selector} textarea, ${selector} button`))if(!config)control.disabled=true;
  }
  for(const id of ["settings-machine","settings-restart","settings-firewall-enable"])if(!config)el(id).disabled=true;
 }
 async function users(){
  let rows;
  if(window.pbsgui.provider?.enabled){const view=await window.pbsgui.invoke("get_proxmox_auth");proxmox=true;rows=view.members.map(username=>({username,role:view.roles[username]||"read_only",enabled:true,master:false}));el("proxmox-endpoint").value=view.endpoint;pin={endpoint:view.endpoint,sha256:view.sha256};el("proxmox-trust").checked=true;el("proxmox-certificate").textContent=`Saved certificate SHA-256: ${view.sha256}`;el("proxmox-save-trust").disabled=false;el("app-users-status").textContent=view.membership_error||`Access group: ${view.group}. Manage membership and passwords in Proxmox. Unmapped members receive Read-only access.`;}
  else{proxmox=false;rows=await window.pbsgui.invoke("list_users");}
  el("app-edit-password").closest("label").classList.toggle("hidden",proxmox);el("app-edit-enabled").closest("label").classList.toggle("hidden",proxmox);
  el("app-users-list").replaceChildren();
  for(const user of rows){const row=document.createElement("p");row.append(document.createTextNode(`${user.username} — ${user.role.replace("_"," ")}${user.master?" (master)":""}${user.enabled?"":" (disabled)"} `));const edit=document.createElement("button");edit.type="button";edit.textContent="Edit";edit.onclick=()=>{el("app-edit-user").value=user.username;el("app-edit-role").value=user.role;el("app-edit-enabled").checked=user.enabled;el("app-edit-password").value="";};row.append(edit);if(!user.master&&!proxmox){const remove=document.createElement("button");remove.type="button";remove.textContent="Delete";remove.onclick=async()=>{if(!confirm(`Delete application user ${user.username}?`))return;try{await window.pbsgui.invoke("delete_user",{username:user.username});await users();}catch(error){el("app-users-status").textContent=String(error);}};row.append(remove);}el("app-users-list").append(row);}
 }
 window.addEventListener("DOMContentLoaded",()=>{
  el("app-users").onclick=async()=>{el("app-users-modal").classList.remove("hidden");try{await users();}catch(error){el("app-users-status").textContent=String(error);}};
  el("app-users-close").onclick=()=>el("app-users-modal").classList.add("hidden");
  el("app-users-form").onsubmit=async event=>{event.preventDefault();try{await window.pbsgui.invoke(proxmox?"set_proxmox_role":"save_user",proxmox?{username:el("app-edit-user").value,role:el("app-edit-role").value}:{username:el("app-edit-user").value,role:el("app-edit-role").value,enabled:el("app-edit-enabled").checked,password:el("app-edit-password").value||null});el("app-edit-password").value="";if(proxmox){await window.pbsgui.signOut();return;}el("app-users-status").textContent="User saved. Existing sessions for this user have been revoked.";await users();}catch(error){el("app-edit-password").value="";el("app-users-status").textContent=String(error);}};
  el("proxmox-endpoint").oninput=()=>{pin=null;joinChallenge=null;el("proxmox-trust").checked=false;el("proxmox-root-password").value="";el("proxmox-certificate").textContent="";};
  el("proxmox-preview").onclick=async()=>{try{pin=null;el("proxmox-trust").checked=false;const endpoint=el("proxmox-endpoint").value.trim();const certificate=await window.pbsgui.invoke("preview_proxmox_certificate",{endpoint});pin={endpoint,sha256:certificate.sha256};el("proxmox-certificate").textContent=JSON.stringify(certificate,null,2);}catch(error){el("proxmox-join-status").textContent=String(error);}};
  el("proxmox-save-trust").onclick=async()=>{try{if(!window.pbsgui.ignoreCertificateErrors&&(!pin||pin.endpoint!==el("proxmox-endpoint").value.trim()||!el("proxmox-trust").checked))throw new Error("Preview, verify and accept the Proxmox certificate first.");el("proxmox-join-status").textContent=await window.pbsgui.invoke("trust_proxmox_certificate",{endpoint:el("proxmox-endpoint").value.trim(),sha256:pin?.sha256||"",confirmed:true});}catch(error){el("proxmox-join-status").textContent=String(error);}};
  el("proxmox-join-form").onsubmit=async event=>{event.preventDefault();const secret=el("proxmox-root-password");const password=secret.value;secret.value="";try{if(!window.pbsgui.ignoreCertificateErrors&&(!pin||pin.endpoint!==el("proxmox-endpoint").value.trim()||!el("proxmox-trust").checked))throw new Error("Preview, verify and accept the Proxmox certificate first.");const result=await window.pbsgui.invoke("join_proxmox",{endpoint:el("proxmox-endpoint").value.trim(),sha256:pin?.sha256||"",password,challenge:joinChallenge});if(result.mfa_required){joinChallenge=result.challenge;el("proxmox-root-label").textContent="Root MFA response (totp:123456 or recovery:CODE)";el("proxmox-join-status").textContent="Complete root MFA to finish setup.";secret.focus();return;}joinChallenge=null;el("proxmox-join-status").textContent="Connected. Sign in through Proxmox as root@pam, then add users to PBS-SQL-Backup and assign PBSGui roles.";await window.pbsgui.signOut();}catch(error){el("proxmox-join-status").textContent=String(error);}};
  el("app-password").onclick=()=>{for(const id of ["app-current-password","app-new-password","app-new-password-confirm"])el(id).value="";el("app-password-modal").classList.remove("hidden");};
  el("app-password-close").onclick=()=>el("app-password-modal").classList.add("hidden");
  el("app-password-form").onsubmit=async event=>{event.preventDefault();try{if(el("app-new-password").value!==el("app-new-password-confirm").value)throw new Error("Passwords do not match.");await window.pbsgui.invoke("change_password",{current:el("app-current-password").value,password:el("app-new-password").value});await window.pbsgui.signOut();}catch(error){el("app-password-status").textContent=String(error);}};
  window.pbsgui.ready.then(permissions);window.addEventListener("pbsgui-signed-in",permissions);
  new MutationObserver(permissions).observe(document.querySelector("main"),{childList:true,subtree:true});
 });
})();
