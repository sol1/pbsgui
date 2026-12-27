// Previewing a channel never saves it or downloads an installer.
(() => {
  const el = (id) => document.getElementById(id);
  const dialog = el("updates-dialog");
  const check = el("updates-check");
  const save = el("updates-save-channel");
  const channel = el("updates-channel");
  const prereleases = el("updates-prereleases");
  const result = el("updates-result");
  const release = el("updates-release");
  const repositories = { original: "sol1/pbsgui", cs: "Cormier-Solutions-LLC/pbsgui" };
  const invoke = (command, args) => window.__TAURI__.core.invoke(command, args);
  let busy = false;
  let ready = false;
  let generation = 0;

  function controls() {
    for (const control of [check, save, channel, prereleases]) control.disabled = busy || !ready;
  }
  function clear(message) {
    release.classList.add("hidden");
    release.removeAttribute("href");
    result.textContent = message;
  }
  controls();

  release.addEventListener("click", async (event) => {
    event.preventDefault();
    if (!release.href) return;
    try {
      await invoke("open_release_page", { url: release.href });
    } catch (error) {
      result.textContent = `Could not open release page: ${String(error)}`;
    }
  });

  el("show-updates").addEventListener("click", async () => {
    if (dialog.open) return;
    dialog.showModal();
    if (busy) return;
    const current = ++generation;
    ready = false;
    controls();
    clear("Loading saved channel…");
    try {
      const saved = await invoke("get_release_channel");
      if (current !== generation) return;
      if (!Object.hasOwn(repositories, saved)) throw new Error("Unknown saved release channel.");
      channel.value = saved;
      ready = true;
      clear("Ready to check GitHub. Previewing does not save changes.");
    } catch (error) {
      if (current === generation) clear(`Could not load channel: ${String(error)}`);
    } finally {
      controls();
    }
  });
  el("updates-close").addEventListener("click", () => dialog.close());
  channel.addEventListener("change", () => clear("Channel changed for preview. Use Save channel to remember it."));
  prereleases.addEventListener("change", () => clear("Release filter changed. Check again to see matching releases."));

  save.addEventListener("click", async () => {
    if (busy || !ready) return;
    busy = true;
    controls();
    clear("Saving channel…");
    try {
      const saved = await invoke("save_release_channel", { channel: channel.value });
      if (saved !== channel.value) throw new Error("Engine saved a different channel.");
      clear("Channel saved. Check now to preview its releases.");
    } catch (error) {
      clear(`Could not save channel: ${String(error)}`);
    } finally {
      busy = false;
      controls();
    }
  });

  check.addEventListener("click", async () => {
    if (busy || !ready) return;
    const selected = channel.value;
    busy = true;
    controls();
    clear("Checking GitHub…");
    try {
      const data = await invoke("check_updates", {
        includePrereleases: prereleases.checked, channel: selected,
      });
      if (data.channel !== selected) throw new Error("Engine returned a different release channel.");
      el("updates-installed").textContent = `Installed engine: ${data.installed_version}`;
      if (data.available) {
        const url = new URL(data.available.url);
        const prefix = `/${repositories[selected]}/releases/tag/`;
        if (url.origin !== "https://github.com" || url.search || url.hash || url.username || url.password ||
            !url.pathname.startsWith(prefix) ||
            !/^v?\d+\.\d+\.\d+(?:-[\w.-]+)?(?:\+[\w.-]+)?$/.test(url.pathname.slice(prefix.length))) {
          throw new Error("Engine returned an unexpected release link.");
        }
        result.textContent = data.source_switch
          ? `Channel change available: ${data.available.version}. This may be equal to or older than the installed version; installation is manual.`
          : `Newer release available: ${data.available.version}`;
        release.href = url.href;
        release.classList.remove("hidden");
      } else {
        const filter = data.include_prereleases ? "stable or prerelease" : "stable";
        result.textContent = data.source_switch
          ? `No matching ${filter} release found for this channel in the latest 100 releases.`
          : `No newer ${filter} release found in the latest 100 releases.`;
      }
    } catch (error) {
      clear(`Could not check for updates: ${String(error)}`);
    } finally {
      busy = false;
      controls();
    }
  });
})();
