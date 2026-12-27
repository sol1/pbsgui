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

test("only an explicit check contacts the engine; duplicate clicks are suppressed", async () => {
  const calls = [];
  let finish;
  const get = setup((command, args) => {
    calls.push([command, args.includePrereleases]);
    return new Promise((resolve) => { finish = resolve; });
  });
  assert.equal(calls.length, 0);
  get("show-updates").click();
  assert.equal(get("updates-dialog").open, true);
  assert.equal(calls.length, 0);
  get("updates-prereleases").checked = true;
  const pending = get("updates-check").click();
  await get("updates-check").click();
  assert.deepEqual(calls, [["check_updates", true]]);
  assert.equal(get("updates-prereleases").disabled, true);
  finish({ installed_version: "0.3.0-rc.8", include_prereleases: true, available: null });
  await pending;
  assert.match(get("updates-result").textContent, /No newer stable or prerelease/);
  assert.equal(get("updates-check").disabled, false);
  get("updates-close").click();
  assert.equal(get("updates-dialog").open, false);
});

test("shows engine version and release link, then clears stale results on failure", async () => {
  let fail = false;
  const opened = [];
  const get = setup(async (command, args) => {
    if (command === "open_release_page") { opened.push(args.url); return; }
    if (fail) throw new Error("HTTP 403");
    return { installed_version: "0.3.0", available: { version: "0.4.0", url: "https://github.com/sol1/pbsgui/releases/tag/v0.4.0" } };
  });
  await get("updates-check").click();
  assert.equal(get("updates-installed").textContent, "Installed engine: 0.3.0");
  assert.match(get("updates-result").textContent, /0.4.0/);
  assert.equal(get("updates-release").href, "https://github.com/sol1/pbsgui/releases/tag/v0.4.0");
  assert.equal(get("updates-release").classList.contains("hidden"), false);
  await get("updates-release").click({ preventDefault() {} });
  assert.deepEqual(opened, ["https://github.com/sol1/pbsgui/releases/tag/v0.4.0"]);
  fail = true;
  await get("updates-check").click();
  assert.match(get("updates-result").textContent, /HTTP 403/);
  assert.equal(get("updates-release").href, undefined);
  assert.equal(get("updates-release").classList.contains("hidden"), true);
  assert.equal(get("updates-check").disabled, false);
});

test("stable is the default and unexpected link destinations cannot be offered", async () => {
  const get = setup(async (_, args) => {
    assert.equal(args.includePrereleases, false);
    return { installed_version: "0.3.0", available: null, include_prereleases: false };
  });
  await get("updates-check").click();
  assert.match(get("updates-result").textContent, /No newer stable release/);
  for (const url of ["https://example.invalid/file.exe", "javascript:alert(1)", "https://github.com/sol1/pbsgui/releases/tag/v1.0.0?redirect=evil", "https://github.com/sol1/pbsgui/releases/tag/v1.0.0/../../evil"]) {
    const invalid = setup(async () => ({ installed_version: "0.3.0", available: { version: "1.0.0", url } }));
    await invalid("updates-check").click();
    assert.match(invalid("updates-result").textContent, /unexpected release link/);
    assert.equal(invalid("updates-release").href, undefined);
  }
});
