const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

async function browser(responses = []) {
  const handlers = {};
  const elements = new Map();
  const calls = [];
  const context = {
    module: { exports: {} }, TextDecoder, Response, console, URLSearchParams,
    location:{origin:"https://pbsgui.example:8079",search:"",pathname:"/"},
    window: { addEventListener: (event, handler) => { handlers[event] = handler; }, dispatchEvent() {} },
    document: { body:{classList:{remove(){},add(){}}}, getElementById(id) {
      if (!elements.has(id)) elements.set(id, { classList: { remove() {}, add() {}, toggle() {} }, focus() {}, value: "" });
      return elements.get(id);
    } },
    fetch: async (url, options) => {
      calls.push({ url, options });
      if (calls.length === 1) return new Response('{"authenticated":true,"user":{"username":"operator","role":"admin"}}');
      const next = responses.shift();
      if (!next) throw new Error("unexpected fetch");
      return next;
    },
  };
  vm.runInNewContext(fs.readFileSync(require.resolve("../transport.js"), "utf8"), context);
  await handlers.DOMContentLoaded();
  return { ...context.module.exports, calls };
}

function stream(chunks) {
  const encoder = new TextEncoder();
  return new Response(new ReadableStream({ start(controller) {
    for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
    controller.close();
  } }), { headers: { "content-type": "application/x-ndjson" } });
}

test("converts only top-level argument names and rejects unknown commands", async () => {
  const { requestFor } = await browser();
  const nested = { source: { type: "files", change_detection: true }, destination: { server_id: "s" } };
  const request = requestFor("save_job", { job: nested, onEvent: {} });
  assert.equal(request.job, nested);
  assert.equal(request.request, "save_job");
  assert.equal("on_event" in request, false);
  const restore = requestFor("restore_sql", { jobId: "job", targetConnectionId: "other", targetDatabase: "copy", point: { kind: "full", backup_time: 123 } });
  assert.equal(restore.target_connection_id, "other");
  assert.equal(restore.point.backup_time, 123);
  assert.throws(() => requestFor("shell", {}), /Unsupported/);
});

test("web transport covers every desktop engine command", async () => {
  const { requestFor } = await browser();
  const rust = fs.readFileSync(require.resolve("../../src-tauri/src/lib.rs"), "utf8");
  const commands = [...rust.matchAll(/#\[tauri::command\]\s*(?:async )?fn (\w+)/g)].map((m) => m[1]);
  for (const name of commands.filter((c) => !["build_info", "engine_status", "engine_ping", "app_auth", "app_request"].includes(c) && !c.startsWith("pick_"))) {
    assert.equal(requestFor(name, {}).request, name);
  }
});

test("preserves frontend reply shapes and surfaces engine failures", async () => {
  const { resultFor } = await browser();
  const settings = { email: { enabled: false } };
  const view = resultFor({ reply: "notifications", settings, has_smtp_password: true, has_webhook_url: false });
  assert.equal(view.settings, settings);
  assert.equal(view.has_smtp_password, true);
  assert.equal("reply" in view, false);
  assert.equal(resultFor({ reply: "encryption_key", info: null }), null);
  assert.throws(() => resultFor({ reply: "finished", success: false, message: "access denied" }), /access denied/);
});

test("guided PBS maps typed replies and arguments without changing credentials", async () => {
  const { requestFor, resultFor } = await browser();
  const connection = {host:"::1",port:8007,username:"backup",realm:"pbs",token_name:"token"};
  const request = requestFor("browse_pbs", {connection, serverId:"saved", fingerprint:"a".repeat(64), secret:null, datastore:"backups"});
  assert.equal(request.server_id, "saved");
  assert.equal(request.connection, connection);
  assert.equal(request.secret, null);
  const certificate = {sha256:"a".repeat(64)};
  assert.equal(resultFor({reply:"pbs_certificate_preview",certificate}),certificate);
  assert.deepEqual(JSON.parse(JSON.stringify(resultFor({reply:"pbs_repository_parts",connection,datastore:"backups",namespace:"team"}))),{connection,datastore:"backups",namespace:"team"});
  assert.equal(resultFor({reply:"pbs_browse",datastores:["backups"],namespaces:["team"],warnings:[]}).namespaces[0],"team");
});

test("streams split NDJSON replies to the existing progress channel", async () => {
  const api = await browser([stream([
    '{"reply":"accepted","job_id":"j"}\n{"reply":"pro',
    'gress","fraction":0.5,"message":"halfway"}\n',
    '{"reply":"finished","success":true,"message":"done"}\n',
  ])]);
  const replies = [];
  await api.invoke("run_job", { id: "j", onEvent: { onmessage: (r) => replies.push(r) } });
  assert.deepEqual(replies.map((r) => r.reply), ["accepted", "progress", "finished"]);
  assert.equal(replies[1].fraction, 0.5);
  const sent = JSON.parse(api.calls[1].options.body);
  assert.deepEqual(sent, { request: "run_job", id: "j" });
  assert.equal(api.calls[1].options.headers["X-PBSGui-Client"], "web");
});

test("does not treat a truncated stream as success or retry mutations", async () => {
  const truncated = await browser([stream(['{"reply":"accepted","job_id":"j"}\n'])]);
  await assert.rejects(truncated.invoke("run_job", { id: "j" }), /before completion/);
  const expired = await browser([new Response('{"error":"expired"}', { status: 401 })]);
  await assert.rejects(expired.invoke("delete_job", { id: "j" }), /expired/);
  assert.equal(expired.calls.length, 2);
});

test("desktop transport authenticates and wraps data through the native adapter", async () => {
  const calls=[],handlers={};
  const elements=new Map(); const el=id=>{if(!elements.has(id))elements.set(id,{classList:{remove(){},add(){},toggle(){}},focus(){}});return elements.get(id);};
  const context={Response,TextDecoder,window:{addEventListener:(event,handler)=>handlers[event]=handler,__TAURI__:{core:{invoke:async(name,args)=>{calls.push({name,args});return name==="app_auth"?{authenticated:true,user:{username:"operator",role:"config"}}:{reply:"jobs",jobs:[]};},Channel:class{}}}},document:{getElementById:el,body:{classList:{remove(){}}}}};
  vm.runInNewContext(fs.readFileSync(require.resolve("../transport.js"),"utf8"),context);
  await handlers.DOMContentLoaded();
  assert.equal(context.window.pbsgui.web,false);
  assert.equal(context.window.pbsgui.webSettings,undefined);
  await context.window.pbsgui.invoke("list_jobs");
  assert.equal(calls[0].name,"app_auth");
  assert.equal(calls[1].args.request.request,"auth_provider");
  assert.equal(calls[2].name,"app_request");
  assert.equal(calls[2].args.request.request,"list_jobs");
});

test("web settings use authenticated fixed routes rather than engine command forwarding", async () => {
  const api = await browser([new Response('{"revision":"one"}'), new Response('{"revision":"two"}'), new Response('{"restarting":true}')]);
  assert.equal((await api.webSettings.get()).revision, "one");
  const input = { revision: "one", listen: "0.0.0.0:8097", enforce_tls: false, session_minutes: 60 };
  assert.equal((await api.webSettings.save(input)).revision, "two");
  await api.webSettings.restart("two");
  assert.deepEqual(api.calls.slice(1).map((call) => [call.url, call.options.method]), [["/api/settings", "GET"], ["/api/settings", "PUT"], ["/api/settings/restart", "POST"]]);
  assert.deepEqual(JSON.parse(api.calls[2].options.body), input);
  for (const call of api.calls.slice(1)) assert.equal(call.options.headers["X-PBSGui-Client"], "web");
});

test("expired settings saves are not replayed after a login prompt", async () => {
  const api = await browser([new Response('{"error":"expired"}', { status: 401 })]);
  await assert.rejects(api.webSettings.save({ revision: "one" }), /expired/);
  assert.equal(api.calls.length, 2);
});
