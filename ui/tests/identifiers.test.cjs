const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const { webcrypto } = require("node:crypto");

const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

// Load the actual UI, without its DOMContentLoaded startup/network polling.
// Forms and handlers run unchanged against inert elements and a mock engine.
function frontend(crypto = { getRandomValues: (bytes) => webcrypto.getRandomValues(bytes) }) {
  const elements = new Map();
  const calls = [];
  function element() {
    return { value: "", checked: false, classList: { add() {}, remove() {}, toggle() {} },
      append() {}, focus() {}, scrollIntoView() {}, querySelectorAll() { return []; } };
  }
  function el(id) {
    if (!elements.has(id)) elements.set(id, element());
    return elements.get(id);
  }
  const context = vm.createContext({
    crypto,
    window: { SqlNative:{fields:()=>({staging:null,replicas:[]}),open(){},clear(){}}, addEventListener() {}, pbsgui: {
      invoke: async (name, args) => {
        calls.push({ name, args });
        if (name === "generate_encryption_key") return { fingerprint: "fixture", key: "fixture-key" };
        return name === "get_encryption_key" ? null : [];
      },
    } },
    document: { getElementById: el, createElement: element },
    alert(message) { assert.fail(`Unexpected UI error: ${message}`); },
  });
  vm.runInContext(fs.readFileSync(require.resolve("../main.js"), "utf8"), context);
  return { context, el, calls };
}

test("uses native UUID generation with its Crypto receiver when available", () => {
  const provider = { randomUUID() { assert.equal(this, provider); return "native-id"; } };
  assert.equal(frontend(provider).context.createId(), "native-id");
});

test("HTTP fallback produces UUID v4 identifiers using browser random bytes", () => {
  const app = frontend({ getRandomValues(bytes) { assert.equal(bytes.length, 16); bytes.fill(255); return bytes; } });
  assert.equal(app.context.createId(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
  const random = frontend();
  const ids = Array.from({ length: 128 }, () => random.context.createId());
  for (const id of ids) assert.match(id, uuid);
  assert.equal(new Set(ids).size, ids.length);
});

test("does not substitute weak randomness when browser crypto is absent", () => {
  assert.throws(() => frontend(null).context.createId(), /Secure random number generation is unavailable/);
});

test("SQL connection test and save work without crypto.randomUUID", async () => {
  const app = frontend();
  app.el("sqlc-name").value = "Production Failover";
  app.el("sqlc-server").value = "SQL-SERVER";
  app.el("sqlc-auth").value = "integrated";
  app.el("sqlc-fci").checked = true;
  await app.context.testSqlConnForm();
  assert.equal(app.calls.find((call) => call.name === "check_sql").args.server, "SQL-SERVER");
  await app.context.submitSqlConnForm({ preventDefault() {} });
  const saved = app.calls.find((call) => call.name === "save_sql_connection").args;
  assert.match(saved.connection.id, uuid);
  assert.equal(saved.connection.auth.kind, "integrated");
  assert.equal(saved.connection.failover_cluster, true);
  assert.equal(saved.secret, null);
});

test("PBS connection test and save work without crypto.randomUUID", async () => {
  const app = frontend();
  app.el("pbs-advanced-mode").checked = true;
  app.el("pbs-name").value = "PBS fixture";
  app.el("pbs-repository").value = "user@pbs!token@backup:store";
  app.el("pbs-fingerprint").value = "fixture-fingerprint";
  app.el("pbs-secret").value = "fixture-token";
  await app.context.testPbsForm();
  await app.context.savePbsServer({ preventDefault() {} });
  for (const name of ["test_pbs_server", "save_pbs_server"]) {
    const request = app.calls.find((call) => call.name === name).args;
    assert.match(request.server.id, uuid);
    assert.equal(request.secret, "fixture-token");
  }
});

test("new job wizard retains its generated ID for encryption-key operations over HTTP", async () => {
  const app = frontend();
  await app.context.openEditor(null);
  const id = vm.runInContext("wizJobId", app.context);
  assert.match(id, uuid);
  assert.equal(app.calls.find((call) => call.name === "get_encryption_key").args.jobId, id);
  await app.context.generateKey();
  assert.equal(app.calls.find((call) => call.name === "generate_encryption_key").args.jobId, id);
  assert.equal(vm.runInContext("wizJobId", app.context), id);
});

test("editing existing SQL/PBS connections and jobs retains IDs without generating any", async () => {
  const app = frontend({});
  vm.runInContext('editingSqlConn = { id: "existing-sql", auth: { kind: "integrated" } }; editingPbs = "existing-pbs";', app.context);
  app.el("sqlc-name").value = "Existing SQL";
  app.el("sqlc-server").value = "SQL-SERVER";
  app.el("sqlc-auth").value = "integrated";
  assert.equal(app.context.gatherSqlConnForm().connection.id, "existing-sql");
  await app.context.submitSqlConnForm({ preventDefault() {} });
  assert.equal(app.calls.find((call) => call.name === "save_sql_connection").args.connection.id, "existing-sql");
  app.el("pbs-name").value = "Existing PBS";
  app.el("pbs-advanced-mode").checked = true;
  app.el("pbs-repository").value = "repository";
  app.el("pbs-fingerprint").value = "fingerprint";
  await app.context.testPbsForm();
  assert.equal(app.calls.find((call) => call.name === "test_pbs_server").args.server.id, "existing-pbs");
  await app.context.savePbsServer({ preventDefault() {} });
  assert.equal(app.calls.find((call) => call.name === "save_pbs_server").args.server.id, "existing-pbs");
  await app.context.openEditor({ id: "existing-job" });
  assert.equal(vm.runInContext("wizJobId", app.context), "existing-job");
});
