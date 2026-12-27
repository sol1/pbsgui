const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const source = fs.readFileSync(require.resolve("../updates.js"), "utf8");

function setup(invoke) {
  const elements = new Map();
  const get = (id) => {
    if (!elements.has(id)) {
      const classes = new Set(["hidden"]);
      elements.set(id, {
        textContent: "", disabled: false, checked: false, href: undefined,
        classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), contains: (c) => classes.has(c) },
        addEventListener(event, fn) { this[event] = fn; },
        removeAttribute(attr) { delete this[attr]; },
        showModal() { this.open = true; }, close() { this.open = false; },
      });
    }
    return elements.get(id);
  };
  vm.runInNewContext(source, { document: { getElementById: get }, window: { __TAURI__: { core: { invoke } } }, URL });
  return get;
}

function mock(saved = "original") {
  const calls = [];
  let answer = { installed_version: "0.3.0", include_prereleases: false, available: null };
  let error;
  const get = setup(async (command, args) => {
    calls.push([command, args && JSON.parse(JSON.stringify(args))]);
    if (command === "get_release_channel") return saved;
    if (command === "save_release_channel") { saved = args.channel; return saved; }
    if (error) throw new Error(error);
    if (command === "check_updates") return { channel: args.channel, ...answer };
  });
  return { get, calls, setAnswer(value) { answer = value; }, setError(value) { error = value; } };
}

test("opening loads only saved preferences; unsaved preview does not change them", async () => {
  const { get, calls } = mock();
  assert.equal(calls.length, 0);
  await get("show-updates").click();
  assert.deepEqual(calls.map(([c]) => c), ["get_release_channel"]);
  assert.equal(get("updates-channel").value, "original");
  get("updates-channel").value = "cs";
  get("updates-channel").change();
  get("updates-prereleases").checked = true;
  await get("updates-check").click();
  assert.deepEqual(calls[1], ["check_updates", { includePrereleases: true, channel: "cs" }]);
  assert.equal(calls.some(([c]) => c === "save_release_channel"), false);
  get("updates-close").click();
  await get("show-updates").click();
  assert.equal(get("updates-channel").value, "original");
});

test("explicitly saving CS preserves it on the next opening without a release request", async () => {
  const { get, calls } = mock("cs");
  await get("show-updates").click();
  assert.equal(get("updates-channel").value, "cs");
  await get("updates-save-channel").click();
  get("updates-close").click();
  await get("show-updates").click();
  assert.equal(get("updates-channel").value, "cs");
  assert.equal(calls.some(([c]) => c === "check_updates"), false);
});

test("a source switch is labeled as manual and the release link opens only on click", async () => {
  const { get, calls, setAnswer } = mock();
  await get("show-updates").click();
  get("updates-channel").value = "cs";
  setAnswer({ installed_version: "0.4.0", source_switch: true, available: { version: "0.4.0-cs.rc.9", url: "https://github.com/Cormier-Solutions-LLC/pbsgui/releases/tag/v0.4.0-cs.rc.9" } });
  await get("updates-check").click();
  assert.match(get("updates-result").textContent, /Channel change available.*manual/);
  assert.equal(calls.some(([c]) => c === "open_release_page"), false);
  await get("updates-release").click({ preventDefault() {} });
  assert.equal(calls.at(-1)[0], "open_release_page");
  get("updates-channel").value = "original";
  get("updates-channel").change();
  assert.equal(get("updates-release").href, undefined);
});

test("duplicates are suppressed and closing/reopening cannot swap an in-flight channel", async () => {
  let finish;
  let checks = 0;
  const get = setup(async (command) => {
    if (command === "get_release_channel") return "cs";
    checks++;
    return new Promise((resolve) => { finish = resolve; });
  });
  await get("show-updates").click();
  const pending = get("updates-check").click();
  await get("updates-check").click();
  assert.equal(checks, 1);
  assert.equal(get("updates-channel").disabled, true);
  get("updates-close").click();
  await get("show-updates").click();
  finish({ channel: "cs", installed_version: "0.4.0-cs.rc.9", available: null, include_prereleases: true });
  await pending;
  assert.equal(get("updates-channel").value, "cs");
  assert.equal(get("updates-channel").disabled, false);
});

test("network failure clears a successful result and cannot leave a stale link", async () => {
  const { get, setAnswer, setError } = mock();
  await get("show-updates").click();
  setAnswer({ installed_version: "0.3.0", available: { version: "0.4.0", url: "https://github.com/sol1/pbsgui/releases/tag/v0.4.0" } });
  await get("updates-check").click();
  assert.match(get("updates-installed").textContent, /0.3.0/);
  assert.equal(get("updates-release").classList.contains("hidden"), false);
  setError("HTTP 403");
  await get("updates-check").click();
  assert.match(get("updates-result").textContent, /HTTP 403/);
  assert.equal(get("updates-release").href, undefined);
  assert.equal(get("updates-check").disabled, false);
});

test("unexpected repository links and mismatched channel responses are rejected", async () => {
  for (const url of ["https://example.invalid/file.exe", "javascript:alert(1)", "https://github.com/Cormier-Solutions-LLC/pbsgui/releases/tag/v0.4.0-cs.rc.9", "https://github.com/sol1/pbsgui/releases/tag/v1.0.0?x=1", "https://github.com/sol1/pbsgui/releases/tag/v1.0.0/../../evil"]) {
    const { get, setAnswer } = mock();
    await get("show-updates").click();
    setAnswer({ installed_version: "0.3.0", available: { version: "1.0.0", url } });
    await get("updates-check").click();
    assert.match(get("updates-result").textContent, /unexpected release link/);
    assert.equal(get("updates-release").href, undefined);
  }
  const { get, setAnswer } = mock();
  await get("show-updates").click();
  setAnswer({ channel: "cs", installed_version: "0.3.0", available: null });
  await get("updates-check").click();
  assert.match(get("updates-result").textContent, /different release channel/);
});

test("failed preferences load cannot silently reset or save an Original default", async () => {
  const calls = [];
  const get = setup(async (command) => { calls.push(command); throw new Error("bad settings"); });
  await get("show-updates").click();
  assert.match(get("updates-result").textContent, /bad settings/);
  await get("updates-check").click();
  await get("updates-save-channel").click();
  assert.deepEqual(calls, ["get_release_channel"]);
  assert.equal(get("updates-save-channel").disabled, true);
});
