// Explicit, read-only checks. There is no startup request or saved update policy.
(() => {
  const el = (id) => document.getElementById(id);
  const dialog = el("updates-dialog");
  const check = el("updates-check");
  const prereleases = el("updates-prereleases");
  const result = el("updates-result");
  const release = el("updates-release");

  release.addEventListener("click", async (event) => {
    event.preventDefault();
    if (!release.href) return;
    try {
      await window.__TAURI__.core.invoke("open_release_page", { url: release.href });
    } catch (error) {
      result.textContent = `Could not open release page: ${String(error)}`;
    }
  });

  el("show-updates").addEventListener("click", () => dialog.showModal());
  el("updates-close").addEventListener("click", () => dialog.close());
  check.addEventListener("click", async () => {
    if (check.disabled) return;
    check.disabled = true;
    prereleases.disabled = true;
    release.classList.add("hidden");
    release.removeAttribute("href");
    result.textContent = "Checking GitHub…";
    try {
      const data = await window.__TAURI__.core.invoke("check_updates", {
        includePrereleases: prereleases.checked,
      });
      el("updates-installed").textContent = `Installed engine: ${data.installed_version}`;
      if (data.available) {
        const url = new URL(data.available.url);
        if (url.origin !== "https://github.com" || url.search || url.hash ||
            url.username || url.password ||
            !/^\/sol1\/pbsgui\/releases\/tag\/v?\d+\.\d+\.\d+(?:-[\w.-]+)?(?:\+[\w.-]+)?$/.test(url.pathname)) {
          throw new Error("Engine returned an unexpected release link.");
        }
        result.textContent = `Newer release available: ${data.available.version}`;
        release.href = url.href;
        release.classList.remove("hidden");
      } else {
        result.textContent = `No newer ${data.include_prereleases ? "stable or prerelease" : "stable"} release found in the latest 100 releases.`;
      }
    } catch (error) {
      result.textContent = `Could not check for updates: ${String(error)}`;
    } finally {
      check.disabled = false;
      prereleases.disabled = false;
    }
  });
})();
