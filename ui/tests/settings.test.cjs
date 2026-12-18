const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

function view(tls = false) {
  const options = { listen: "0.0.0.0:8079", public_url: "", enforce_tls: tls, restrict_public_url: false, session_minutes: 30 };
  return { deployment_version: "0.4.0-cormier-core.6 (fixture)", firewall_command: "New-NetFirewallRule -DisplayName 'PBSGui web 8079' -Direction Inbound -Protocol TCP -LocalPort 8079 -Action Allow", saved: { ...options }, active: { ...options }, certificate: { mode: "machine", fingerprint_sha256: null },
    revision: "first", restart_required: false, can_restart: true, restart_in_progress: false, last_restart_error: null };
}

test("Settings displays the executable deployment version and configured-port command", async () => {
  const app = page({ get: async () => view() });
  await app.context.loadWebSettings();
  assert.equal(app.el("settings-deployment").textContent, "Deployment: 0.4.0-cormier-core.6 (fixture)");
  assert.match(app.el("settings-firewall-command").value, /PBSGui web 8079.*-LocalPort 8079 -Action Allow$/);
});

test("firewall copy works over HTTP without the Clipboard API", async () => {
  const app = page({ get: async () => view() });
  let selected = false, copied = "";
  app.el("settings-firewall-command").focus = () => {};
  app.el("settings-firewall-command").select = () => { selected = true; };
  app.context.document.execCommand = (command) => { copied = command; return true; };
  await app.context.loadWebSettings();
  await app.context.copyWebFirewallCommand();
  assert.equal(selected, true); assert.equal(copied, "copy");
  assert.match(app.el("settings-firewall-result").textContent, /elevated PowerShell/);
});

test("failed automatic firewall configuration retains the manual command", async () => {
  const command = "New-NetFirewallRule -DisplayName 'PBSGui web 8585' -Direction Inbound -Protocol TCP -LocalPort 8585 -Action Allow";
  const app = page({ get: async () => view(), firewall: async (revision) => {
    assert.equal(revision, "first");
    return { success: false, message: "No permission. Copy the command.", command };
  } });
  await app.context.loadWebSettings(); await app.context.enableWebFirewall();
  assert.equal(app.el("settings-firewall-command").value, command);
  assert.match(app.el("settings-status").textContent, /Copy the displayed command/);
  assert.equal(app.el("settings-status").dataset.kind, "error");
});

function page(api, protocol = "http:") {
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) elements.set(id, { value: "", checked: false, dataset: {}, files: [], classList: { add() {}, remove() {}, toggle() {} } });
    return elements.get(id);
  }
  const context = vm.createContext({ URL, location: { protocol, href: `${protocol}//backup.example:8079/#settings` },
    confirm: () => true, window: { addEventListener() {}, pbsgui: { webSettings: api } }, document: { getElementById: el } });
  vm.runInContext(fs.readFileSync(require.resolve("../main.js"), "utf8"), context);
  return { context, el };
}

test("settings stage listener/TLS/session changes without applying them or enabling HTTP uploads", async () => {
  let current = view();
  let saved;
  let restarts = 0;
  const app = page({ get: async () => current, save: async (input) => {
    saved = JSON.parse(JSON.stringify(input));
    current = { ...current, saved: { ...input }, revision: "second", restart_required: true };
    return current;
  }, restart: async () => { restarts++; } });
  await app.context.loadWebSettings();
  assert.equal(app.el("settings-cert-install").disabled, true);
  app.el("settings-listen").value = "0.0.0.0:8097";
  app.el("settings-tls").checked = true;
  app.el("settings-session").value = "90";
  await app.context.saveWebSettings({ preventDefault() {} });
  assert.deepEqual(saved, { revision: "first", listen: "0.0.0.0:8097", enforce_tls: true, session_minutes: 90, public_url: "", restrict_public_url: false });
  assert.equal(restarts, 0);
  assert.equal(app.el("settings-cert-install").disabled, true, "TLS must actually be active before upload");
  assert.match(app.el("settings-active").textContent, /HTTP, sessions 30/);
  assert.match(app.el("settings-pending").textContent, /Restart to apply/);
});

test("stale/failed saves show the error and preserve unsaved form values", async () => {
  const app = page({ get: async () => view(), save: async () => { throw new Error("Settings changed. Reload settings."); } });
  await app.context.loadWebSettings();
  app.el("settings-listen").value = "0.0.0.0:9000";
  await app.context.saveWebSettings({ preventDefault() {} });
  assert.equal(app.el("settings-status").dataset.kind, "error");
  assert.match(app.el("settings-status").textContent, /Settings changed/);
  assert.equal(app.el("settings-listen").value, "0.0.0.0:9000");
  assert.equal(app.el("settings-save").disabled, false);
});

test("HTTP certificate actions never read or send a private-key file", async () => {
  let uploads = 0;
  const app = page({ get: async () => view(), installCertificate: async () => { uploads++; } });
  await app.context.loadWebSettings();
  app.el("settings-key-file").files = [{ text() { assert.fail("HTTP private key read"); } }];
  app.el("settings-key-file").value = "selected";
  await app.context.installWebCertificate({ preventDefault() {} });
  assert.equal(uploads, 0);
  assert.equal(app.el("settings-key-file").value, "");
  assert.match(app.el("settings-status").textContent, /HTTPS/);
});

test("HTTPS certificate install is separate, clears file fields and preserves TLS", async () => {
  const current = view(true);
  let upload;
  let restarted = false;
  const app = page({ get: async () => current, installCertificate: async (input) => {
    upload = input;
    return { ...current, revision: "certificate", certificate: { mode: "custom", fingerprint_sha256: "public-fingerprint" }, restart_required: true };
  }, restart: async () => { restarted = true; } }, "https:");
  await app.context.loadWebSettings();
  app.el("settings-cert-file").files = [{ size: 10, text: async () => "fixture-cert" }];
  app.el("settings-key-file").files = [{ size: 10, text: async () => "fixture-key" }];
  app.el("settings-cert-file").value = app.el("settings-key-file").value = "selected";
  await app.context.installWebCertificate({ preventDefault() {} });
  assert.equal(upload.certificate_pem, "fixture-cert");
  assert.equal(upload.private_key_pem, "fixture-key");
  assert.equal(app.el("settings-cert-file").value, "");
  assert.equal(app.el("settings-key-file").value, "");
  assert.equal(app.el("settings-tls").checked, true);
  assert.equal(restarted, false);
  assert.ok(!app.el("settings-cert-summary").textContent.includes("fixture-key"));
});

test("restart requires confirmation and shows a reconnect URL without replaying changes", async () => {
  let restarts = 0;
  const current = view();
  current.saved = { ...current.saved, listen: "0.0.0.0:8097", enforce_tls: true };
  const app = page({ get: async () => current, restart: async (revision) => { assert.equal(revision, "first"); restarts++; } });
  await app.context.loadWebSettings();
  app.context.confirm = () => false;
  await app.context.restartWebSettings();
  assert.equal(restarts, 0);
  app.context.confirm = () => true;
  await app.context.restartWebSettings();
  assert.equal(restarts, 1);
  assert.equal(app.el("settings-next-url").href, "https://backup.example:8097/#settings");
  assert.equal(app.el("settings-save").disabled, true);
});

test("reconnect URLs retain explicit ports and handle IPv6 and restricted origins", () => {
  const app = page({});
  const options = view().saved;
  assert.equal(app.context.settingsUrl({ ...options, listen: "0.0.0.0:80", enforce_tls: true }), "https://backup.example:80/#settings");
  assert.equal(app.context.settingsUrl({ ...options, listen: "[::]:8097" }), "http://backup.example:8097/#settings");
  assert.equal(app.context.settingsUrl({ ...options, listen: "[::1]:8097" }), "http://[::1]:8097/#settings");
  assert.equal(app.context.settingsUrl({ ...options, restrict_public_url: true, public_url: "https://backup.test:8097" }), "https://backup.test:8097");
});

test("same-address restart reconnect forces a fresh page instead of a fragment-only navigation", async () => {
  let reloaded = false;
  const app = page({ get: async () => view(), restart: async () => ({ restarting: true }) });
  app.context.location.reload = () => { reloaded = true; };
  app.context.location.assign = () => assert.fail("Same-address reconnect should reload");
  await app.context.loadWebSettings();
  await app.context.restartWebSettings();
  app.el("settings-next-url").onclick({ preventDefault() {} });
  assert.equal(reloaded, true);
});

test("listener diagnostics render the existing success/failure styles and escaped warnings", async () => {
  const app = page({ get: async () => view(), test: async () => ({
    checks: [{ name: "TCP", passed: true, detail: "open" }, { name: "Engine", passed: false, detail: "offline" }],
    warnings: ["<untrusted>"],
  }) });
  await app.context.loadWebSettings();
  await app.context.testWebSettings();
  assert.match(app.el("settings-checks").innerHTML, /check-ok/);
  assert.match(app.el("settings-checks").innerHTML, /check-fail/);
  assert.match(app.el("settings-checks").innerHTML, /&lt;untrusted&gt;/);
});
