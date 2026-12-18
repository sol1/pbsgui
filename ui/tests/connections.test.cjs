const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const { webcrypto } = require("node:crypto");

const cert = { server: "backup.example", port: 8007, sha256: "a".repeat(64), subject: "CN=self signed", issuer: "CN=self signed", not_before: "Jan 1 2019", not_after: "Jan 1 2020", dns_names: ["other.example"], pem: "-----BEGIN CERTIFICATE-----\nfixture\n-----END CERTIFICATE-----" };
function page(handler = async () => undefined) {
  const elements = new Map(), calls = [], alerts = [];
  const el = (id) => {
    if (!elements.has(id)) elements.set(id, { value: "", checked: false, dataset: {}, classList: { add() {}, remove() {}, toggle() {} }, focus() {}, select() {}, append() {}, scrollIntoView() {}, querySelectorAll() { return []; } });
    return elements.get(id);
  };
  const context = vm.createContext({ URL, crypto: { getRandomValues: (bytes) => webcrypto.getRandomValues(bytes) }, window: { SqlNative:{fields:()=>({staging:null,replicas:[]}),open(){},clear(){}}, addEventListener() {}, pbsgui: { invoke: async (name, args) => {
    calls.push({ name, args: args && JSON.parse(JSON.stringify(args)) });
    const result = await handler(name, args);
    if (result !== undefined) return result;
    if (name.startsWith("preview_")) return { ...cert };
    return name.startsWith("list_") ? [] : "OK";
  } } }, document: { getElementById: el, createElement: () => ({ classList: { add() {}, remove() {} }, append() {} }) }, alert: (text) => alerts.push(String(text)) });
  vm.runInContext(fs.readFileSync(require.resolve("../main.js"), "utf8"), context);
  return { el, context, calls, alerts };
}
function fields(app) {
  app.context.resetPbsForm();
  for (const [id, value] of Object.entries({ "pbs-name": "Main PBS", "pbs-host": "backup.example", "pbs-port": "8007", "pbs-username": "backup", "pbs-realm": "pbs", "pbs-token-name": "pbsgui", "pbs-secret": "fixture-token", "pbs-datastore-manual": "store", "pbs-namespace-manual": "team/project" })) app.el(id).value = value;
  app.el("pbs-manual-destination").checked = true;
  app.context.updatePbsControls();
}
async function accept(app) { await app.context.previewPbsCertificate(); app.context.acceptPbsCertificate(); }

test("guided PBS setup previews without credentials and requires explicit acceptance", async () => {
  const app = page(); fields(app);
  assert.equal(app.el("pbs-save").disabled, true);
  await app.context.previewPbsCertificate();
  assert.deepEqual(app.calls[0], { name: "preview_pbs_certificate", args: { host: "backup.example", port: 8007 } });
  assert.throws(() => app.context.gatherPbsForm(), /accept/);
  assert.match(app.el("pbs-cert-details").innerHTML, /Jan 1 2020/);
  app.context.acceptPbsCertificate();
  assert.equal(app.el("pbs-save").disabled, false);
  await app.context.savePbsServer({ preventDefault() {} });
  const requests = app.calls.filter((call) => ["test_pbs_server", "save_pbs_server"].includes(call.name));
  assert.deepEqual(requests.map((call) => call.name), ["test_pbs_server", "save_pbs_server"]);
  assert.equal(requests[1].args.server.repository, "backup@pbs!pbsgui@backup.example:8007:store/team/project");
  assert.equal(requests[1].args.server.fingerprint, cert.sha256);
  assert.equal(requests[1].args.secret, "fixture-token");
  assert.deepEqual(app.alerts, []);
});

test("failed permission test prevents saving a guided PBS connection", async () => {
  const app = page(async (name) => { if (name === "test_pbs_server") throw new Error("No Datastore.Backup"); }); fields(app); await accept(app);
  await app.context.savePbsServer({ preventDefault() {} });
  assert.equal(app.calls.some((call) => call.name === "save_pbs_server"), false);
  assert.match(app.alerts[0], /No Datastore.Backup/);
  assert.equal(app.el("pbs-save").disabled, false);
});

test("destination discovery selects an accessible namespace without inventing root access", async () => {
  const app = page(async (name) => name === "browse_pbs" ? { datastores: ["store"], namespaces: ["team/project"], selected_datastore: "store", warnings: [] } : undefined);
  fields(app); app.el("pbs-manual-destination").checked = false; await accept(app);
  await app.context.loadPbsDestinations();
  assert.equal(app.el("pbs-namespace").value, "team/project");
  assert.doesNotMatch(app.el("pbs-namespace").innerHTML, /Root namespace/);
  assert.equal(app.context.gatherPbsForm().server.repository, "backup@pbs!pbsgui@backup.example:8007:store/team/project");
});

test("late certificate previews cannot approve a changed target", async () => {
  let complete;
  const app = page(async (name) => name === "preview_pbs_certificate" ? new Promise((resolve) => { complete = resolve; }) : undefined);
  fields(app);
  const pending = app.context.previewPbsCertificate();
  app.el("pbs-host").value = "changed.example"; app.context.resetPbsCertificate(); complete(cert); await pending;
  app.context.acceptPbsCertificate();
  assert.throws(() => app.context.gatherPbsForm(), /accept/);
  assert.equal(app.el("pbs-save").disabled, true);
});

test("PBS certificate and destination metadata is escaped before rendering", async () => {
  const app = page(async (name) => name === "preview_pbs_certificate" ? { ...cert, subject: "<script>bad()</script>", pem: "<img onerror=bad()>" } : undefined);
  fields(app); await app.context.previewPbsCertificate();
  assert.doesNotMatch(app.el("pbs-cert-details").innerHTML, /<script>|<img/);
  assert.match(app.el("pbs-cert-details").innerHTML, /&lt;script&gt;/);
});

test("HTTPS addresses and IPv6 produce full repository references without user formatting", async () => {
  const app = page(); fields(app);
  app.el("pbs-host").value = "https://[::1]:8443/";
  await accept(app);
  assert.equal(app.context.gatherPbsForm().server.repository, "backup@pbs!pbsgui@[::1]:8443:store/team/project");
  app.el("pbs-host").value = "backup.example:9443"; app.context.resetPbsCertificate(); await accept(app);
  assert.equal(app.context.gatherPbsForm().server.repository, "backup@pbs!pbsgui@backup.example:9443:store/team/project");
});

test("editing preserves a saved secret only for the same host and token identity", async () => {
  const app = page(async (name) => name === "parse_pbs_repository" ? { connection: { host: "backup.example", port: 8007, username: "backup", realm: "pbs", token_name: "pbsgui" }, datastore: "store", namespace: "team" } : undefined);
  await app.context.editPbsServer({ id: "saved", name: "Saved", repository: "backup@pbs!pbsgui@backup.example:8007:store/team", fingerprint: cert.sha256 });
  assert.equal(app.context.gatherPbsForm().secret, null);
  app.el("pbs-token-name").value = "other"; app.context.updatePbsControls();
  assert.equal(app.el("pbs-save").disabled, true);
  assert.throws(() => app.context.gatherPbsForm(), /token secret/);
  app.el("pbs-secret").value = "replacement"; app.context.updatePbsControls();
  assert.equal(app.context.gatherPbsForm().secret, "replacement");
});

test("Advanced entry retains offline save support without discovery or rewriting", async () => {
  const app = page(); app.el("pbs-advanced-mode").checked = true;
  for (const [id, value] of Object.entries({ "pbs-name": "Manual", "pbs-repository": "u@pbs!t@host:store", "pbs-fingerprint": "accepted-manually", "pbs-secret": "fixture" })) app.el(id).value = value;
  await app.context.savePbsServer({ preventDefault() {} });
  assert.equal(app.calls[0].name, "save_pbs_server");
  assert.equal(app.calls[0].args.server.repository, "u@pbs!t@host:store");
});

test("SQL trust accepts an invalid certificate only after preview and explicit acceptance", async () => {
  const app = page();
  for (const [id, value] of Object.entries({ "sqlc-name": "SQL", "sqlc-server": "SQLHOST", "sqlc-port": "1433", "sqlc-auth": "integrated" })) app.el(id).value = value;
  app.el("sqlc-trust").checked = true;
  assert.throws(() => app.context.gatherSqlConnForm(), /Preview/);
  await app.context.previewSqlCertificate();
  assert.throws(() => app.context.gatherSqlConnForm(), /Preview/);
  app.context.acceptSqlCertificate();
  assert.equal(app.context.gatherSqlConnForm().connection.trust_server_certificate.sha256, cert.sha256);
  await app.context.testSqlConnForm();
  assert.equal(app.calls.find((call) => call.name === "check_sql").args.trustServerCertificate.sha256, cert.sha256);
  app.el("sqlc-port").value = "1444"; app.context.resetSqlCertificate();
  assert.throws(() => app.context.gatherSqlConnForm(), /Preview/);
  app.el("sqlc-trust").checked = false;
  assert.equal(app.context.gatherSqlConnForm().connection.trust_server_certificate, null);
});
