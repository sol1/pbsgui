// The same screens run in Tauri and in a browser. Only this transport knows
// about IPC versus HTTP. A browser's file picker cannot select server paths.
(function () {
  "use strict";
  if (window.__TAURI__?.core) {
    window.pbsgui = { ...window.__TAURI__.core, ready: Promise.resolve(), web: false };
    return;
  }

  class Channel { onmessage = () => {}; }
  const STREAMING = new Set(["run_job", "restore", "restore_sql", "restore_sql_to_file"]);
  const COMMANDS = new Set([
    "list_jobs", "save_job", "delete_job", "run_job", "cancel_job", "list_running",
    "list_snapshots", "list_files", "restore", "discover_sql", "probe_sql", "check_sql", "preview_sql_certificate",
    "list_sql_snapshots", "get_sql_restore_window", "restore_sql", "restore_sql_to_file",
    "list_sql_connections", "save_sql_connection", "delete_sql_connection", "list_relay_agents",
    "list_pbs_servers", "save_pbs_server", "delete_pbs_server", "test_pbs_server", "preview_pbs_certificate", "browse_pbs", "parse_pbs_repository",
    "generate_encryption_key", "import_encryption_key", "get_encryption_key", "clear_encryption_key",
    "get_notifications", "save_notifications", "get_metrics", "save_metrics", "test_notification",
  ]);
  let loginPending;
  let firstLogin;
  const ready = new Promise((resolve) => { firstLogin = resolve; });

  async function api(path, options = {}) {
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
    document.getElementById("web-login").classList.remove("hidden");
    document.getElementById("web-key").focus();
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
            await api("/api/session", { method: "POST", body: JSON.stringify({ key: key.value }) });
            key.value = "";
            document.getElementById("web-login").classList.add("hidden");
            loginPending = null;
            firstLogin();
            resolve();
            window.dispatchEvent(new Event("pbsgui-signed-in"));
          } catch (e) { key.value = ""; error.textContent = e.message; }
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
    await ready;
    if (loginPending) await loginPending;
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
  window.pbsgui = { invoke, Channel, ready, web: true, webSettings };
  // Exposed only in the Node test VM, never on a real browser window.
  if (typeof module !== "undefined") module.exports = { requestFor, resultFor, invoke, webSettings };
  window.addEventListener("DOMContentLoaded", async () => {
    document.getElementById("web-signout").classList.remove("hidden");
    document.getElementById("web-signout").onclick = async () => {
      try { await api("/api/session", { method: "DELETE" }); location.reload(); }
      catch (error) { document.getElementById("web-login-error").textContent = error.message; showLogin(); }
    };
    try { await api("/api/session"); firstLogin(); }
    catch { showLogin(); }
  });
})();
