// The same screens run in Tauri and in a browser. Only this transport knows
// about IPC versus HTTP. A browser's file picker cannot select server paths.
(function () {
  "use strict";
  const native = window.__TAURI__?.core;

  class Channel { onmessage = () => {}; }
  const STREAMING = new Set(["run_job", "restore", "restore_sql", "restore_sql_to_file"]);
  const COMMANDS = new Set([
    "list_jobs", "save_job", "delete_job", "run_job", "cancel_job", "list_running",
    "list_snapshots", "list_files", "restore", "discover_sql", "probe_sql", "check_sql", "preview_sql_certificate",
    "list_sql_snapshots", "get_sql_restore_window", "restore_sql", "restore_sql_to_file",
    "list_sql_connections", "save_sql_connection", "delete_sql_connection", "list_relay_agents",
    "get_backup_service_setup", "enroll_backup_service", "remove_backup_service", "get_backup_service_config", "configure_backup_service",
    "list_pbs_servers", "save_pbs_server", "delete_pbs_server", "test_pbs_server", "preview_pbs_certificate", "browse_pbs", "parse_pbs_repository",
    "generate_encryption_key", "import_encryption_key", "get_encryption_key", "clear_encryption_key",
    "get_notifications", "save_notifications", "get_metrics", "save_metrics", "test_notification",
    "list_users", "save_user", "delete_user", "change_password",
    "get_proxmox_auth", "preview_proxmox_certificate", "trust_proxmox_certificate", "join_proxmox", "set_proxmox_role",
    "sql_provision_preview", "sql_provision_apply", "check_sql_backup", "list_sql_pending",
    "backup_configuration", "inspect_configuration_backup", "restore_configuration", "save_configuration_job",
    "get_tls_settings", "save_tls_settings",
    "get_updates", "save_update_settings", "check_updates", "download_update", "install_update",
  ]);
  let loginPending;
  let firstLogin;
  let initialized = true;
  let setupKey = null;
  let provider = null;
  let mfaChallenge = null;
  const ready = new Promise((resolve) => { firstLogin = resolve; });

  async function api(path, options = {}) {
    if (native && path === "/api/session") {
      let result;
      if (options.method === "DELETE") { await native.invoke("app_auth", {request:{request:"auth_logout"}}); return new Response(null,{status:204}); }
      if (options.method === "POST") {
        const value=JSON.parse(options.body); const action=value.action || "login";
        const request=action==="provider"?{request:"auth_provider"}:action==="proxmox"?{request:"auth_proxmox",username:value.username,password:value.password,challenge:value.challenge||null}:action==="unlock"?{request:"auth_unlock",key:value.key}:action==="bootstrap"?{request:"auth_bootstrap",key:value.key,username:value.username,password:value.password}:{request:"auth_login",username:value.username,password:value.password};
        result=await native.invoke("app_auth",{request});
      } else {
        try {result=await native.invoke("app_auth",{request:{request:"auth_whoami"}});} catch {result=await native.invoke("app_auth",{request:{request:"auth_status"}});}const p=await native.invoke("app_auth",{request:{request:"auth_provider"}});result.provider=p.provider;
      }
      return new Response(JSON.stringify(result));
    }
    const response = await fetch(path, {
      credentials: "same-origin",
      ...options,
      headers: { "Content-Type": "application/json", "X-PBSGui-Client": "web", ...options.headers },
    });
    if (!response.ok) {
      const problem = await response.json().catch(() => ({}));
      if (response.status === 401 && path !== "/api/session") {
        // Never replay a mutating operation after re-authentication.
        showLogin();
      }
      throw new Error(problem.error || `Request failed (${response.status})`);
    }
    return response;
  }

  function showLogin() {
    document.body.classList.add("app-locked");
    document.getElementById("web-login").classList.remove("hidden");
    const unlocking=!initialized && setupKey===null;
    document.getElementById("app-key-label").classList.toggle("hidden",!unlocking);
    document.getElementById("app-account-fields").classList.toggle("hidden",unlocking);
    document.getElementById("app-confirm-label").classList.toggle("hidden",initialized);
    document.getElementById("app-login-help").textContent=mfaChallenge?"Enter your Proxmox MFA response, for example totp:123456 or recovery:CODE. For security-key realms, use a fully authenticated Proxmox session ticket.":provider?.enabled?"Sign in through Proxmox VE. Membership in PBS-SQL-Backup is required. Local administrator accepts its saved password or a CLI-generated one-use token. OpenID and security-key users can use a fully authenticated Proxmox ticket as the password.":unlocking?"Enter the initial access key from pbsgui-config, or generate a one-use admin token locally to begin Proxmox setup.":!initialized?"Create the master administrator. A username and password are required before application access.":"Sign in with your application username and password, or a CLI-generated admin token.";
    document.getElementById("app-password-label").textContent=mfaChallenge?"MFA response":provider?.enabled?"Password, Proxmox ticket, or local admin token":"Password or admin token";
    document.getElementById("app-realm-label").classList.toggle("hidden",!provider?.enabled);
    const selectedRealm=document.getElementById("app-realm").value;
    document.getElementById("app-openid").classList.toggle("hidden",!!native || !provider?.realms?.some(r=>r.realm===selectedRealm && r.type==="openid"));
    document.getElementById("web-login-title").textContent=initialized?"Sign in to PBSGui":"Set up PBSGui";
    document.getElementById("web-login-submit").textContent=unlocking?"Continue":!initialized?"Create master administrator":"Sign in";
    document.getElementById(unlocking?"web-key":"app-username").focus();
    if (!loginPending) {
      loginPending = new Promise((resolve) => {
        document.getElementById("web-login-form").onsubmit = async (event) => {
          event.preventDefault();
          const key = document.getElementById("web-key");
          const error = document.getElementById("web-login-error");
          const submit = document.getElementById("web-login-submit");
          submit.disabled = true;
          error.textContent = "";
          try {
            if (!initialized && setupKey===null) {
              await api("/api/session",{method:"POST",body:JSON.stringify({action:"unlock",key:key.value})});
              setupKey=key.value;key.value="";showLogin();return;
            }
            let username=document.getElementById("app-username").value.trim();
            const realm=document.getElementById("app-realm").value;
            if(provider?.enabled && realm && username!=="admin" && !username.includes("@"))username+=`@${realm}`;
            if(username.includes("@") && !native && location.protocol!=="https:")throw new Error("Proxmox sign-in requires HTTPS. Enable TLS with pbsgui-config before entering Proxmox credentials.");
            const password=document.getElementById("app-login-password").value;
            if (!username || !password) throw new Error("Enter username and password.");
            if (!initialized && password!==document.getElementById("app-confirm-password").value) throw new Error("Passwords do not match.");
            const response=await api("/api/session", { method: "POST", body: JSON.stringify({ action:provider?.enabled && username.includes("@")?"proxmox":initialized?"login":"bootstrap", key:setupKey||"",username,password,challenge:mfaChallenge }) });
            const state=await response.json();
            if(state.provider?.mfa_required){mfaChallenge=state.provider.challenge;document.getElementById("app-login-password").value="";showLogin();return;}
            if (!state.authenticated || !state.user) throw new Error("Sign-in was not confirmed.");
            mfaChallenge=null;
            window.pbsgui.user=state.user; initialized=true;setupKey=null;
            document.getElementById("app-login-password").value="";document.getElementById("app-confirm-password").value="";
            key.value = "";
            document.getElementById("web-login").classList.add("hidden");
            document.body.classList.remove("app-locked");
            loginPending = null;
            firstLogin();
            resolve();
            window.dispatchEvent(new Event("pbsgui-signed-in"));
          } catch (e) { key.value = ""; document.getElementById("app-login-password").value=""; error.textContent = e?.message || String(e); }
          finally { submit.disabled = false; }
        };
      });
    }
    return loginPending;
  }

  function requestFor(command, args) {
    if (!COMMANDS.has(command)) throw new Error(`Unsupported command: ${command}`);
    const result = { request: command };
    // Convert only argument names. Nested Job/SqlAuth/Schedule objects already
    // use the IPC schema's snake_case fields and must remain untouched.
    for (const [key, value] of Object.entries(args)) {
      if (key !== "onEvent") result[key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`)] = value;
    }
    return result;
  }

  function resultFor(reply) {
    switch (reply.reply) {
      case "pong": return "connected";
      case "jobs": case "running": return reply.jobs;
      case "saved": return reply.id;
      case "deleted": return null;
      case "snapshots": return reply.snapshots;
      case "files": return reply.files;
      case "sql_instances": return reply.instances;
      case "sql_probe": return reply.probe;
      case "sql_certificate_preview": return reply.certificate;
      case "sql_checks": return reply.checks;
      case "sql_restore_window": return reply.window;
      case "sql_connections": return reply.connections;
      case "pbs_servers": return reply.servers;
      case "users": return reply.users;
      case "auth_user": return reply.user;
      case "proxmox_auth": return reply.view;
      case "configuration_backup": return reply.view;
      case "tls_settings": return reply;
      case "updates": return reply.view;
      case "sql_provision_preview": return reply.view;
      case "sql_provisioned": return reply;
      case "sql_pending": return reply.operations;
      case "backup_service_management": return reply.view;
      case "pbs_certificate_preview": return reply.certificate;
      case "pbs_browse": case "pbs_repository_parts": {
        const {reply: _tag, ...view} = reply;
        return view;
      }
      case "relay_agents": return reply.agents;
      case "encryption_key": return reply.info;
      case "notifications": {
        const { reply: _tag, ...view } = reply;
        return view;
      }
      case "metrics": return reply.settings;
      case "finished":
        if (!reply.success) throw new Error(reply.message);
        return reply.message;
      case "error": throw new Error(reply.message);
      default: throw new Error("Engine returned an unexpected reply");
    }
  }

  async function invoke(command, args = {}) {
    if(!native && command==="join_proxmox" && location.protocol!=="https:")throw new Error("Proxmox setup requires HTTPS. Enable TLS with pbsgui-config before entering root credentials.");
    if(!native && ["backup_configuration","inspect_configuration_backup","restore_configuration","save_configuration_job"].includes(command) && location.protocol!=="https:")throw new Error("Configuration recovery passwords require HTTPS. Enable TLS or use the local CLI.");
    await ready;
    if (loginPending) await loginPending;
    if (native) {
      try {
        if (COMMANDS.has(command) && !STREAMING.has(command)) return resultFor(await native.invoke("app_request",{request:requestFor(command,args)}));
        return await native.invoke(command,args);
      } catch(error) {
        if (/sign in|session expired|session is|account is unavailable|Proxmox VE is unreachable|Proxmox sign-in configuration/i.test(String(error))) showLogin();
        throw error;
      }
    }
    if (command.startsWith("pick_")) {
      return serverPath(command);
    }
    if (command === "build_info") {
      const info = await (await api("/api/info")).json();
      return `Internal / v${info.version} (${info.build})`;
    }
    if (command === "engine_status" || command === "engine_ping") {
      try {
        await api("/health/ready");
        return command === "engine_status" ? true : "connected";
      } catch (error) {
        if (command === "engine_status") return false;
        throw error;
      }
    }
    const response = await api("/api/request", { method: "POST", body: JSON.stringify(requestFor(command, args)) });
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    let last;
    let terminal = false;
    try {
      while (true) {
        const { value, done } = await reader.read();
        buffer += decoder.decode(value, { stream: !done });
        const lines = buffer.split("\n");
        buffer = lines.pop();
        for (const line of lines) {
          if (!line.trim()) continue;
          last = JSON.parse(line);
          if (STREAMING.has(command)) args.onEvent?.onmessage(last);
          if (["accepted", "progress", "log"].includes(last.reply)) continue;
          terminal = true;
          if (last.reply === "error") throw new Error(last.message);
        }
        if (done) break;
      }
      if (buffer.trim() || !terminal) throw new Error("Engine connection ended before completion; check the job status before retrying");
      if (STREAMING.has(command)) {
        if (last.reply !== "finished") throw new Error("Engine did not confirm completion");
        return null;
      }
      return resultFor(last);
    } finally { await reader.cancel().catch(() => {}); reader.releaseLock(); }
  }

  // Enter server paths rather than uploading files from the browser computer.
  let pathPending;
  function serverPath(command) {
    if (pathPending) return Promise.reject(new Error("A server path dialog is already open"));
    return new Promise((resolve) => {
      pathPending = true;
      const modal = document.getElementById("server-path-modal");
      const input = document.getElementById("server-path-value");
      document.getElementById("server-path-error").textContent = "";
      document.getElementById("server-path-title").textContent = command === "pick_destination" ? "Server destination folder" : "Server source paths";
      input.value = "";
      modal.classList.remove("hidden");
      input.focus();
      const finish = (paths) => {
        pathPending = false;
        modal.classList.add("hidden");
        resolve(command === "pick_destination" ? paths[0] || null : paths);
      };
      document.getElementById("server-path-form").onsubmit = (event) => {
        event.preventDefault();
        const paths = input.value.split(/\r?\n/).map((p) => p.trim()).filter(Boolean);
        const valid = paths.length && paths.every((p) => /^(?:[a-zA-Z]:[\\/]|\\\\[^\\]+\\[^\\]+|\/)/.test(p))
          && (command !== "pick_destination" || paths.length === 1);
        document.getElementById("server-path-error").textContent = valid ? "" : "Enter absolute server paths; destinations require exactly one folder.";
        if (valid) finish(paths);
      };
      document.getElementById("server-path-cancel").onclick = () => finish([]);
    });
  }

  async function settingsRequest(path, method = "GET", value) {
    await ready;
    if (loginPending) await loginPending;
    const response = await api(path, { method, ...(value === undefined ? {} : { body: JSON.stringify(value) }) });
    return response.json();
  }
  const webSettings = {
    get: () => settingsRequest("/api/settings"),
    save: (value) => settingsRequest("/api/settings", "PUT", value),
    installCertificate: (value) => settingsRequest("/api/settings/certificate", "POST", value),
    useMachineCertificate: (revision) => settingsRequest("/api/settings/certificate/machine", "POST", { revision }),
    restart: (revision) => settingsRequest("/api/settings/restart", "POST", { revision }),
    test: () => settingsRequest("/api/settings/test", "POST", {}),
    firewall: (revision) => settingsRequest("/api/settings/firewall", "POST", { revision }),
  };
  window.pbsgui = { invoke, Channel:native?.Channel || Channel, ready, web: !native, ...(native?{}:{webSettings}), user:null, signOut:async()=>{try{await api("/api/session",{method:"DELETE"});}finally{location.reload();}} };
  // Exposed only in the Node test VM, never on a real browser window.
  if (typeof module !== "undefined") module.exports = { requestFor, resultFor, invoke, webSettings };
  window.addEventListener("DOMContentLoaded", async () => {
    document.getElementById("app-openid").onclick=async()=>{try{const realm=document.getElementById("app-realm").value;const redirect_url=location.origin;const result=await (await api("/api/session",{method:"POST",body:JSON.stringify({action:"openid_start",realm,redirect_url})})).json();const flow=result.provider;if(!flow?.url||!flow.state)throw new Error("Proxmox did not start OpenID authentication.");sessionStorage.setItem("pbsgui-oidc",JSON.stringify({state:flow.state,redirect_url,created:Date.now()}));location.assign(flow.url);}catch(error){document.getElementById("web-login-error").textContent=String(error);}};
    document.getElementById("web-signout").classList.remove("hidden");
    document.getElementById("web-signout").onclick = async () => {
      try { await window.pbsgui.signOut(); }
      catch (error) { document.getElementById("web-login-error").textContent = error.message; showLogin(); }
    };
    try {
      if(!native){const params=new URLSearchParams(location.search);if(params.has("code")||params.has("state")){const stored=sessionStorage.getItem("pbsgui-oidc");sessionStorage.removeItem("pbsgui-oidc");history.replaceState(null,"",location.pathname);const flow=stored?JSON.parse(stored):null;if(!flow || flow.state!==params.get("state") || flow.redirect_url!==location.origin || !Number.isFinite(flow.created) || Date.now()<flow.created || Date.now()-flow.created>600000)throw new Error("OpenID sign-in state is missing or expired. Start sign-in again.");await api("/api/session",{method:"POST",body:JSON.stringify({action:"openid_finish",state:flow.state,code:params.get("code"),redirect_url:flow.redirect_url})});}}
      const state=await (await api("/api/session")).json();provider=state.provider||null;window.pbsgui.provider=provider;
      if(provider?.enabled){const select=document.getElementById("app-realm");select.replaceChildren();for(const realm of provider.realms||[]){const option=document.createElement("option");option.value=realm.realm;option.textContent=`${realm.realm} (${realm.type})`;select.append(option);}const local=document.createElement("option");local.value="";local.textContent="Local administrator (password or recovery token)";select.append(local);select.onchange=()=>{mfaChallenge=null;document.getElementById("app-login-password").value="";showLogin();};}
      if (state.authenticated && state.user) {window.pbsgui.user=state.user;document.body.classList.remove("app-locked");firstLogin();}else{initialized=state.initialized!==false;showLogin();} }
    catch (error) { document.getElementById("web-login-error").textContent=String(error);showLogin(); }
  });
})();
