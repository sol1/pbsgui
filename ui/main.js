// pbsgui frontend: manage backup jobs, run them, and browse/restore snapshots.
// Runs in a browser or the Tauri shell through the shared transport.

const { invoke, Channel } = window.pbsgui;
const el = (id) => document.getElementById(id);

// randomUUID is restricted to secure contexts; getRandomValues also works on
// HTTP LAN origins, which the web host supports by default. Keep UUID v4 IDs
// cryptographically random in both transports.
function createId() {
  const provider = globalThis.crypto;
  if (typeof provider?.randomUUID === "function") return provider.randomUUID();
  if (typeof provider?.getRandomValues !== "function") {
    throw new Error("Secure random number generation is unavailable in this browser. Use a current browser.");
  }
  const bytes = provider.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

let editing = null; // job being edited, or null for a new job
let currentSources = [];
let browseJobId = null;
let snapshotTime = null;
let backupIdTouched = false; // has the user edited the Backup id directly?
let wizStep = 0; // current job-wizard step
let sqlConnCache = []; // saved SQL connections, for the wizard's source step
let sqlDbModels = {}; // database name -> recovery model, from the last probe (for guidance)
let sqlDbAg = {}; // database name -> in an Always On availability group (from the last probe)
let sqlDbSystem = {}; // database name -> system database (master/model/msdb), from the last probe
let sqlAgName = null; // Availability Group name from the last probe, or null if standalone
let wizJobId = null; // stable id for the job being edited (used to key its encryption key)
let wizKeySet = false; // does the job being edited have an encryption key stored?

// Active/recent run output streams, keyed by a generated run id. The run panel
// shows one at a time and is swappable between them (tabs); each run buffers its
// own log + progress so switching shows full history.
const runs = new Map();
let selectedRunId = null;
let runSeq = 0;
const runningJobs = new Set(); // job ids with a UI-initiated run in progress
let jobsCache = []; // last-loaded jobs, for re-resolving a job by id
// Jobs the engine reports as running (manual OR scheduled), polled so a backup
// still going in the background is visible the moment the window is opened.
// jobId -> { job_id, started, fraction, message }.
let engineRunning = new Map();
let runningPollTimer = null;

// Derive a PBS-safe snapshot group id from a job name.
function slug(s) {
  const out = s
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[-.]+|[-.]+$/g, "")
    .slice(0, 60);
  return out;
}

// The engine's PBS-safe slug for the database part of a snapshot group
// (backup.rs sanitize): keep [a-z0-9._-] lowercased, everything else becomes _.
// Distinct from slug(), which derives a backup id from a free-form job name.
function sanitizeGroupPart(s) {
  return s
    .toLowerCase()
    .replace(/[^a-z0-9._-]/g, "_");
}

function escapeHtml(s) {
  return String(s).replace(
    /[&<>"]/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c],
  );
}

function loadingHtml(text) {
  return `<div class="loading"><span class="spinner"></span>${escapeHtml(text)}</div>`;
}

function mkbtn(text, cls, fn) {
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = text;
  if (cls) b.className = cls;
  b.onclick = fn;
  return b;
}

function formatBytes(n) {
  if (n === null || n === undefined) return "?";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

// Weekdays in display order (Monday first) with the engine's numbering
// (0 = Sunday .. 6 = Saturday).
const WEEKDAYS = [
  [1, "Mon"],
  [2, "Tue"],
  [3, "Wed"],
  [4, "Thu"],
  [5, "Fri"],
  [6, "Sat"],
  [0, "Sun"],
];

function hhmm(hour, minute) {
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

function weekdaysSummary(days) {
  const set = new Set(days);
  const key = [...set].sort().join(",");
  if (key === "0,1,2,3,4,5,6") return "daily";
  if (key === "1,2,3,4,5") return "weekdays";
  if (key === "0,6") return "weekends";
  return WEEKDAYS.filter(([d]) => set.has(d))
    .map(([, name]) => name)
    .join(", ");
}

function scheduleSummary(s) {
  if (!s) return "";
  if (s.kind === "interval") return `every ${s.minutes} min`;
  if (s.kind === "daily") return `daily ${hhmm(s.hour, s.minute)}`;
  if (s.kind === "weekly") return `${weekdaysSummary(s.days)} ${hhmm(s.hour, s.minute)}`;
  if (s.kind === "monthly") return `monthly day ${s.day} ${hhmm(s.hour, s.minute)}`;
  return "manual";
}

// The weekday checkboxes inside container `id` (built once).
function renderWeekdayPicker(id) {
  const host = el(id);
  if (host.childElementCount) return;
  for (const [day, name] of WEEKDAYS) {
    const label = document.createElement("label");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.value = String(day);
    const span = document.createElement("span");
    span.textContent = name;
    label.append(cb, span);
    host.append(label);
  }
}

function setWeekdays(id, days) {
  renderWeekdayPicker(id);
  const set = new Set(days);
  for (const cb of el(id).querySelectorAll("input")) cb.checked = set.has(Number(cb.value));
}

function getWeekdays(id) {
  return Array.from(el(id).querySelectorAll("input:checked"))
    .map((cb) => Number(cb.value))
    .sort((a, b) => a - b);
}

// Read a daily / weekly / monthly schedule from its fields. Throws a message
// for the user when the fields cannot make a schedule.
function readTimedSchedule(kind, timeId, daysId, mdayId) {
  const [hour, minute] = el(timeId)
    .value.split(":")
    .map((x) => parseInt(x, 10) || 0);
  if (kind === "weekly") {
    const days = getWeekdays(daysId);
    if (!days.length) throw "Pick at least one day for the weekly schedule.";
    return { kind, days, hour, minute };
  }
  if (kind === "monthly") {
    const day = parseInt(el(mdayId).value, 10);
    if (!(day >= 1 && day <= 31)) throw "The day of the month must be between 1 and 31.";
    return { kind, day, hour, minute };
  }
  return { kind: "daily", hour, minute };
}

// Fill the time, weekday, and month-day fields from a schedule, with defaults
// (02:00, Sunday, the 1st) for the parts it does not set.
function fillTimedSchedule(s, timeId, daysId, mdayId) {
  const timed = s && ["daily", "weekly", "monthly"].includes(s.kind);
  el(timeId).value = timed ? hhmm(s.hour, s.minute) : "02:00";
  setWeekdays(daysId, s?.kind === "weekly" ? s.days : [0]);
  el(mdayId).value = s?.kind === "monthly" ? s.day : 1;
}

// Short labels for the one-line job summary; fuller labels for the dashboard badge.
const SQL_PLAN_LABEL = {
  point_in_time: "point-in-time",
  daily_restore_points: "restore points",
  secondary_copy: "copy",
};
const SQL_PLAN_BADGE = {
  point_in_time: "point-in-time",
  daily_restore_points: "daily restore points",
  secondary_copy: "secondary copy",
};

function sourceSummary(job) {
  const s = job.source || {};
  if (s.type === "configuration") return "PBSGui configuration and credentials";
  if (s.type === "sql") {
    const plan = SQL_PLAN_LABEL[s.protection?.plan] || "backup";
    return `SQL ${plan}: ${(s.databases || []).length} db(s)`;
  }
  return `Files: ${(s.sources || []).length} source(s)`;
}

function destSummary(job) {
  const d = job.destination || {};
  if (d.type === "folder") return `folder ${d.path}`;
  if(job.source?.type==="configuration")return "PBS (password-encrypted configuration)";
  return job.encrypted ? "PBS (encrypted)" : "PBS";
}

// Browse/restore supports file and SQL backups to PBS.
function isBrowsable(job) {
  return (
    job.destination?.type === "pbs" &&
    ["files","sql","configuration"].includes(job.source?.type)
  );
}

function showView(which) {
  if (["jobs", "browse", "sql", "services", "pbs", "notify", "settings"].includes(which) && location.hash !== `#${which}`) {
    history.pushState(null, "", `#${which}`);
  }
  el("jobs-view").classList.toggle("hidden", which !== "jobs");
  el("editor").classList.toggle("hidden", which !== "editor");
  el("browse-view").classList.toggle("hidden", which !== "browse");
  el("sql-view").classList.toggle("hidden", which !== "sql");
  el("services-view").classList.toggle("hidden", which !== "services");
  el("pbs-view").classList.toggle("hidden", which !== "pbs");
  el("notify-view").classList.toggle("hidden", which !== "notify");
  el("settings-view").classList.toggle("hidden", which !== "settings");
  el("tab-jobs").classList.toggle("active", which === "jobs" || which === "editor");
  el("tab-browse").classList.toggle("active", which === "browse");
  el("tab-sql").classList.toggle("active", which === "sql");
  el("tab-services").classList.toggle("active", which === "services");
  el("tab-pbs").classList.toggle("active", which === "pbs");
  el("tab-notify").classList.toggle("active", which === "notify");
  el("tab-settings").classList.toggle("active", which === "settings");
}

async function checkEngine() {
  try {
    const ok = await invoke("engine_status");
    el("engine-status").textContent = ok ? "running" : "not reachable";
  } catch (err) {
    el("engine-status").textContent = "not reachable";
  }
}

// --- Jobs ---------------------------------------------------------------

async function loadJobs() {
  let jobs;
  try {
    jobs = await invoke("list_jobs");
  } catch (err) {
    el("jobs-summary").innerHTML = "";
    el("jobs-list").innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  jobsCache = jobs;
  const list = el("jobs-list");
  list.innerHTML = "";
  if (!jobs.length) {
    el("jobs-summary").innerHTML = "";
    list.innerHTML = '<div class="placeholder">No jobs yet. Click "New job".</div>';
    return;
  }
  renderJobsSummary(jobs);
  for (const job of jobs) {
    const cls = jobStatusClass(job);
    const chip = { ok: "ok", warn: "warnings", fail: "failed" }[cls] || "never run";
    const card = document.createElement("div");
    card.className = "job-card status-" + cls;
    const failed = cls === "fail";
    card.innerHTML =
      '<div class="job-card-main">' +
      '<div class="job-card-top">' +
      '<span class="status-dot"></span>' +
      `<span class="job-name">${escapeHtml(job.name)}</span>` +
      `<span class="chip chip-${cls}">${chip}</span>` +
      '<span class="spacer"></span>' +
      jobBadges(job) +
      "</div>" +
      `<div class="job-meta">${escapeHtml(sourceSummary(job))} <span class="arrow">&rarr;</span> ` +
      `${escapeHtml(destSummary(job))} <span class="dot-sep"></span> last backup ${escapeHtml(relativeTime(job.last_run))}</div>` +
      (failed
        ? `<div class="job-error" title="${escapeHtml(job.last_status)}">${escapeHtml(job.last_status)}</div>`
        : "") +
      (cls === "warn"
        ? `<div class="job-warning" title="${escapeHtml(job.last_status.slice(WARNING_PREFIX.length))}">` +
          `${escapeHtml(job.last_status.slice(WARNING_PREFIX.length))}</div>`
        : "") +
      '<div class="job-running hidden"><div class="mini-track">' +
      '<div class="mini-bar"></div></div><span class="mini-msg"></span></div>' +
      "</div>" +
      '<div class="job-spark"><div class="spark-wrap"><div class="spark-empty">&hellip;</div></div>' +
      '<div class="spark-label"></div></div>' +
      '<div class="job-actions"></div>';
    const runBtn = mkbtn("Run", "primary", null);
    runBtn.dataset.jobRun = job.id;
    setRunButtonState(runBtn, job.id);
    card.querySelector(".job-actions").append(
      runBtn,
      mkbtn("Edit", "", () => openEditor(job)),
      mkbtn("Delete", "", () => deleteJob(job)),
    );
    list.append(card);

    // Lazily fill the size-over-time sparkline so the list paints immediately.
    fetchJobHistory(job).then((points) => {
      const wrap = card.querySelector(".spark-wrap");
      const label = card.querySelector(".spark-label");
      if (!points.length) {
        wrap.innerHTML = '<div class="spark-empty">no snapshots</div>';
        return;
      }
      wrap.innerHTML = sparkBars(points);
      label.innerHTML = `${escapeHtml(formatBytes(points[points.length - 1].s))} <span class="muted">latest</span>`;
    });
  }
  // Reflect any in-progress runs (including background ones) on the fresh cards.
  updateCardProgress();
}

// The engine records a run that succeeded with skipped files or other
// warnings as "warning: <summary>".
const WARNING_PREFIX = "warning: ";

// Healthy / warnings / failed / never-run, from the last recorded outcome
// ("ok", "warning: ...", or an error).
function jobStatusClass(job) {
  if (!job.last_run) return "never";
  if (job.last_status === "ok") return "ok";
  if (job.last_status?.startsWith(WARNING_PREFIX)) return "warn";
  return "fail";
}

function renderJobsSummary(jobs) {
  const ok = jobs.filter((j) => jobStatusClass(j) === "ok").length;
  const warn = jobs.filter((j) => jobStatusClass(j) === "warn").length;
  const fail = jobs.filter((j) => jobStatusClass(j) === "fail").length;
  const never = jobs.filter((j) => jobStatusClass(j) === "never").length;
  const enc = jobs.filter((j) => j.encrypted).length;
  const tile = (n, label, kind) =>
    `<div class="stat stat-${kind}"><div class="stat-num">${n}</div><div class="stat-label">${label}</div></div>`;
  el("jobs-summary").innerHTML =
    tile(jobs.length, "jobs", "all") +
    tile(ok, "healthy", "ok") +
    tile(warn, "warnings", "warn") +
    tile(fail, "failed", "fail") +
    tile(never, "never run", "idle") +
    tile(enc, "encrypted", "enc");
}

// Config badges: source type, encryption, and the protection plan or schedule.
function jobBadges(job) {
  const out = [];
  const sql = job.source?.type === "sql";
  out.push(`<span class="badge badge-src">${sql ? "SQL Server" : job.source?.type === "configuration" ? "PBSGui configuration" : "Files"}</span>`);
  if (job.source?.type === "configuration") out.push('<span class="badge badge-enc">password encrypted</span>');
  if (sql && job.source.protection) {
    const plan = job.source.protection.plan;
    out.push(`<span class="badge">${escapeHtml(SQL_PLAN_BADGE[plan] || plan)}</span>`);
  } else {
    out.push(`<span class="badge">${escapeHtml(scheduleSummary(job.schedule))}</span>`);
  }
  if (job.encrypted) out.push('<span class="badge badge-enc">&#128274; encrypted</span>');
  return out.join("");
}

// A short, human "2h ago" style stamp from a unix-seconds time.
function relativeTime(unixSec) {
  if (!unixSec) return "never";
  const diff = Date.now() / 1000 - unixSec;
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}d ago`;
  return new Date(unixSec * 1000).toLocaleDateString();
}

// Snapshot {time, size} points for a job's size-over-time graph. SQL jobs read the
// first database's snapshots; folder destinations have none (returns empty).
async function fetchJobHistory(job) {
  try {
    let snaps;
    if (job.source?.type === "sql") {
      const dbs = job.source.databases || [];
      if (!dbs.length) return [];
      snaps = await invoke("list_sql_snapshots", { jobId: job.id, database: dbs[0] });
    } else {
      snaps = await invoke("list_snapshots", { jobId: job.id });
    }
    return snaps
      .map((s) => ({ t: s.backup_time, s: s.size || 0 }))
      .sort((a, b) => a.t - b.t);
  } catch (e) {
    return [];
  }
}

// A compact bar sparkline (inline SVG, no chart lib) of the last backups' sizes.
function sparkBars(points) {
  const w = 160;
  const h = 40;
  const gap = 2;
  const pts = points.slice(-24);
  const n = pts.length;
  const max = Math.max(...pts.map((p) => p.s), 1);
  const bw = (w - gap * (n - 1)) / n;
  let bars = "";
  pts.forEach((p, i) => {
    const bh = Math.max(2, (p.s / max) * (h - 2));
    const x = i * (bw + gap);
    const last = i === n - 1 ? " spark-bar-last" : "";
    bars += `<rect class="spark-bar${last}" x="${x.toFixed(1)}" y="${(h - bh).toFixed(1)}" width="${bw.toFixed(1)}" height="${bh.toFixed(1)}" rx="1"/>`;
  });
  return `<svg class="spark" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" role="img" aria-label="backup size over time">${bars}</svg>`;
}

function renderSources(list) {
  currentSources = [...list];
  const c = el("sources");
  c.innerHTML = "";
  if (!currentSources.length) {
    c.innerHTML = '<div class="muted">none selected</div>';
    return;
  }
  currentSources.forEach((p, i) => {
    const row = document.createElement("div");
    row.className = "source-row";
    const span = document.createElement("span");
    span.textContent = p;
    row.append(
      span,
      mkbtn("remove", "", () => {
        currentSources.splice(i, 1);
        renderSources(currentSources);
      }),
    );
    c.append(row);
  });
}

function updateScheduleFields() {
  const k = el("f-schedule-kind").value;
  el("interval-fields").classList.toggle("hidden", k !== "interval");
  el("weekly-fields").classList.toggle("hidden", k !== "weekly");
  el("monthly-fields").classList.toggle("hidden", k !== "monthly");
  el("daily-fields").classList.toggle("hidden", !["daily", "weekly", "monthly"].includes(k));
}

const WIZ_STEPS = ["source", "dest", "schedule"];

function showWizStep(n) {
  wizStep = Math.max(0, Math.min(n, WIZ_STEPS.length - 1));
  WIZ_STEPS.forEach((name, i) => {
    el(`wiz-step-${name}`).classList.toggle("hidden", i !== wizStep);
    el(`wiz-tab-${name}`).classList.toggle("wiz-active", i === wizStep);
  });
  el("wiz-back").disabled = wizStep === 0;
  const last = wizStep === WIZ_STEPS.length - 1;
  el("wiz-next").classList.toggle("hidden", last);
  el("wiz-save").classList.toggle("hidden", !last);
}

function updateSourceType() {
  const sql = el("f-source-type").value === "sql";
  const configuration = el("f-source-type").value === "configuration";
  el("src-configuration").classList.toggle("hidden", !configuration);
  el("job-encryption").classList.toggle("hidden", configuration);
  el("src-sql").classList.toggle("hidden", !sql);
  el("src-files").classList.toggle("hidden", sql || configuration);
  // SQL jobs schedule from the protection plan, so the generic schedule controls
  // are hidden on the Schedule step.
  el("schedule-controls").classList.toggle("hidden", sql);
  el("sql-schedule-note").classList.toggle("hidden", !sql);
}

const SQL_PLAN_HELP = {
  point_in_time:
    "Restore to any moment: pbsgui takes scheduled full backups plus frequent log backups (which also truncate the log). The database must be in FULL or BULK_LOGGED recovery.",
  daily_restore_points:
    "Restore to each scheduled backup. pbsgui takes full backups only. Fine for SIMPLE-recovery databases; a FULL-recovery database's log would keep growing under this plan.",
  secondary_copy:
    "A safety copy alongside another backup tool: copy-only full backups that never disturb the other tool's log chain. No point-in-time recovery through pbsgui.",
};

// Reflect the chosen protection plan: show the log interval only for
// point-in-time, the full time only for a daily schedule, and refresh guidance.
function updateSqlPlan() {
  const plan = el("f-sql-plan").value;
  el("f-sql-plan-help").textContent = SQL_PLAN_HELP[plan] || "";
  el("f-sql-log-row").classList.toggle("hidden", plan !== "point_in_time");
  const full = el("f-sql-full-kind").value;
  el("f-sql-full-time-row").classList.toggle("hidden", full === "manual");
  el("f-sql-weekdays-row").classList.toggle("hidden", full !== "weekly");
  el("f-sql-mday-row").classList.toggle("hidden", full !== "monthly");
  renderSqlGuidance();
}

// Per selected database, whether the chosen plan can deliver its restore outcome,
// with the copyable fix when it cannot. Uses each database's recovery model from
// the last probe; nothing shows until databases are loaded.
function renderSqlGuidance() {
  const host = el("f-sql-guidance");
  host.innerHTML = "";
  const plan = el("f-sql-plan").value;
  const checked = Array.from(el("sql-db-pick").querySelectorAll("input:checked")).map((c) => c.value);
  for (const name of checked) {
    const model = (sqlDbModels[name] || "").toUpperCase();
    if (!model) continue; // unknown until probed
    const simple = model === "SIMPLE";
    let level = "ok";
    let text = "";
    if (plan === "point_in_time" && simple) {
      level = "fail";
      text = `${name}: point-in-time needs FULL recovery, but it is SIMPLE. Run: ALTER DATABASE [${name}] SET RECOVERY FULL; then take a full backup.`;
    } else if (plan === "daily_restore_points" && !simple) {
      level = "warn";
      text = `${name}: in ${model} recovery, but this plan does not back up the log, so the log will grow. Choose "any moment in time", or run: ALTER DATABASE [${name}] SET RECOVERY SIMPLE;`;
    } else if (plan === "secondary_copy") {
      level = "ok";
      text = `${name}: copy-only safety copy. Make sure another tool backs up the log.`;
    } else {
      text = `${name}: ${model} recovery, ready for this plan.`;
    }
    const row = document.createElement("div");
    row.className = "check-row check-" + level;
    row.textContent = text;
    host.append(row);

    if (sqlDbAg[name]) {
      // Default the snapshot group to the AG name so every replica's job lands on
      // the same group (one continuous chain) with no coordination between nodes.
      if (sqlAgName && !backupIdTouched) el("f-backup-id").value = slug(sqlAgName);
      const grp = sqlAgName
        ? ` We set the snapshot group to the Availability Group name "${sqlAgName}" so every replica's job writes one continuous chain; keep this backup id identical on each node.`
        : "";
      const ag = document.createElement("div");
      ag.className = "check-row check-warn";
      const where =
        plan === "point_in_time"
          ? "full backups run on the primary and log backups on the replica SQL Server prefers for backups (the group's backup preference)"
          : "it backs up on the replica SQL Server prefers for backups (a copy-only full on a secondary)";
      ag.textContent = `${name} is in an Always On group. Install pbsgui on every replica with this same job and the same PBS server and token; ${where}. The pbsgui instances need no connection to each other.${grp}`;
      host.append(ag);
    }

    if (sqlDbSystem[name]) {
      const sys = document.createElement("div");
      sys.className = "check-row check-warn";
      sys.textContent = `${name} is a system database: use "Daily restore points" (it cannot do point-in-time). Back up master, model, and msdb on every node, since they are not part of an Availability Group. Restoring master needs the instance started in single-user mode, a manual step.`;
      host.append(sys);
    }
  }
  // Database selection and the plan (log groups or not) feed the group preview.
  updateGroupPreview();
}

// Show the exact PBS snapshot groups this job will write, mirroring the
// engine's naming (backup.rs sql_group_and_archive): files jobs write the
// backup id itself; SQL jobs write id-database per database, plus
// id-database-log when the point-in-time plan takes log backups. Duplicates
// are flagged here because the engine refuses to save a colliding job.
function updateGroupPreview() {
  const host = el("group-preview");
  if (!host) return;
  const id = el("f-backup-id").value.trim() || slug(el("f-name").value);
  if (el("f-dest-type").value !== "pbs" || !id) {
    host.innerHTML = "";
    return;
  }
  let groups;
  if (el("f-source-type").value === "sql") {
    const dbs = Array.from(el("sql-db-pick").querySelectorAll("input:checked")).map((c) => c.value);
    if (!dbs.length) {
      host.innerHTML = "";
      return;
    }
    const logs = el("f-sql-plan").value === "point_in_time";
    groups = dbs.flatMap((db) => {
      const g = `${id}-${sanitizeGroupPart(db)}`;
      return logs ? [g, `${g}-log`] : [g];
    });
  } else {
    groups = [id];
  }
  const counts = new Map();
  for (const g of groups) counts.set(g, (counts.get(g) || 0) + 1);
  const dup = [...counts.entries()].find(([, n]) => n > 1);
  host.innerHTML =
    "Writes PBS groups: " + [...counts.keys()].map((g) => `<code>${escapeHtml(g)}</code>`).join(", ") +
    (dup
      ? `<div class="check-row check-fail">two databases would share the group '${escapeHtml(dup[0])}'; the save will be refused - change the backup id or deselect one</div>`
      : "");
}

function updateDestType() {
  const folder = el("f-dest-type").value === "folder";
  el("dest-folder").classList.toggle("hidden", !folder);
  el("dest-pbs").classList.toggle("hidden", folder);
  updateGroupPreview();
}

// --- Client-side encryption key management (per job, keyed by wizJobId) ---

function updateEncryptArea() {
  el("enc-key-area").classList.toggle("hidden", !el("f-encrypt").checked);
}

// Reflect whether a key is stored, by fingerprint. The raw key is shown only at
// create/import time (in the modal), never re-revealed from here.
function setKeyStatus(info) {
  wizKeySet = !!info;
  const status = el("enc-key-status");
  status.classList.toggle("muted", !info);
  status.textContent = info
    ? `Key set (stored for restore). Fingerprint ${info.fingerprint}`
    : "No key yet.";
}

async function refreshKeyStatus() {
  let info = null;
  try {
    info = await invoke("get_encryption_key", { jobId: wizJobId });
  } catch (err) {
    info = null; // engine offline or no key: treat as none
  }
  setKeyStatus(info);
}

function showKeyModal(info) {
  el("key-modal-key").value = info.key;
  el("key-modal-fp").value = info.fingerprint;
  el("key-modal-copy").textContent = "Copy key";
  el("key-modal").classList.remove("hidden");
}

async function generateKey() {
  if (wizKeySet && !confirm("Replace the existing key? Backups made with the old key will need it to restore.")) {
    return;
  }
  try {
    // Replacing means clearing the old key first (generate refuses to overwrite).
    if (wizKeySet) await invoke("clear_encryption_key", { jobId: wizJobId });
    const info = await invoke("generate_encryption_key", { jobId: wizJobId });
    setKeyStatus(info);
    showKeyModal(info);
  } catch (err) {
    alert("could not generate a key: " + err);
  }
}

async function importKey() {
  const key = el("import-modal-key").value.trim();
  if (!key) return alert("Paste a base64 key to import.");
  try {
    const info = await invoke("import_encryption_key", { jobId: wizJobId, key });
    setKeyStatus(info);
    el("import-modal").classList.add("hidden");
    showKeyModal(info);
  } catch (err) {
    alert("could not import the key: " + err);
  }
}

async function copyKeyToClipboard() {
  try {
    await navigator.clipboard.writeText(el("key-modal-key").value);
    el("key-modal-copy").textContent = "Copied";
    setTimeout(() => (el("key-modal-copy").textContent = "Copy key"), 1500);
  } catch (err) {
    el("key-modal-key").select(); // clipboard blocked: let the user copy manually
  }
}

function renderDbCheckboxes(databases, checked) {
  const checkedSet = new Set(checked || []);
  const c = el("sql-db-pick");
  if (!databases.length) {
    c.innerHTML = '<div class="muted">no databases</div>';
    return;
  }
  c.innerHTML = "";
  for (const name of databases) {
    const row = document.createElement("label");
    row.className = "file-row";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.value = name;
    cb.checked = checkedSet.has(name);
    cb.onchange = renderSqlGuidance;
    const span = document.createElement("span");
    const model = sqlDbModels[name];
    span.textContent = model ? `${name}  (${model})` : name;
    row.append(cb, span);
    c.append(row);
  }
  renderSqlGuidance();
}

async function loadDatabasesForConn() {
  const conn = sqlConnCache.find((c) => c.id === el("f-sql-conn").value);
  if (!conn) return alert("Pick a SQL connection first.");
  const checked = Array.from(el("sql-db-pick").querySelectorAll("input:checked")).map((c) => c.value);
  el("sql-db-pick").innerHTML = loadingHtml("loading databases...");
  try {
    const probe = await invoke("probe_sql", {
      server: conn.server,
      port: conn.port ?? null,
      auth: conn.auth,
      password: null,
      connectionId: conn.id,
      trustServerCertificate: conn.trust_server_certificate ?? null,
    });
    sqlDbModels = {};
    sqlDbAg = {};
    sqlAgName =
      probe.topology?.topology === "availability_group" ? probe.topology.group_name : null;
    for (const d of probe.databases) {
      sqlDbModels[d.name] = d.recovery_model;
      sqlDbAg[d.name] = !!d.in_availability_group;
      sqlDbSystem[d.name] = !!d.system;
    }
    renderDbCheckboxes(
      probe.databases.map((d) => d.name),
      checked,
    );
  } catch (err) {
    el("sql-db-pick").innerHTML = `<div class="placeholder">could not load databases: ${escapeHtml(err)}</div>`;
  }
}

async function populateJobPickers(job) {
  try {
    sqlConnCache = await invoke("list_sql_connections");
  } catch (err) {
    sqlConnCache = [];
  }
  const connSel = el("f-sql-conn");
  connSel.innerHTML = "";
  for (const c of sqlConnCache) {
    const o = document.createElement("option");
    o.value = c.id;
    o.textContent = `${c.name} (${c.server})`;
    connSel.append(o);
  }
  let servers = [];
  try {
    servers = await invoke("list_pbs_servers");
  } catch (err) {
    /* engine offline */
  }
  const pbsSel = el("f-pbs-server");
  pbsSel.innerHTML = "";
  for (const s of servers) {
    const o = document.createElement("option");
    o.value = s.id;
    o.textContent = `${s.name} (${s.repository})`;
    pbsSel.append(o);
  }
  if (job?.source?.type === "sql" && job.source.connection_id) connSel.value = job.source.connection_id;
  if (job?.destination?.type === "pbs" && job.destination.server_id) {
    pbsSel.value = job.destination.server_id;
  }
}

async function openEditor(job) {
  editing = job || null;
  // A stable id from the start so an encryption key can be stored under it
  // before the job is first saved.
  wizJobId = job?.id || createId();
  el("editor-title").textContent = job ? "Edit job" : "New job";
  el("f-name").value = job?.name || "";
  await populateJobPickers(job);

  const source = job?.source || { type: "files" };
  el("f-source-type").value = source.type;
  el("f-config-password").value = "";
  el("f-config-password-confirm").value = "";
  renderSources(source.type === "files" ? source.sources || [] : []);
  el("f-excludes").value = (source.type === "files" ? source.excludes || [] : []).join("\n");
  el("f-change-detection").checked = source.type === "files" ? !!source.change_detection : false;
  sqlDbModels = {};
  sqlDbAg = {};
  sqlAgName = null;
  if (source.type === "sql") {
    renderDbCheckboxes(source.databases || [], source.databases || []);
  } else {
    el("sql-db-pick").innerHTML = '<div class="muted">Pick a connection and load its databases.</div>';
  }
  // Protection plan + cadences.
  const protection = source.type === "sql" ? source.protection || {} : {};
  const plan = protection.plan || "point_in_time";
  el("f-sql-plan").value = plan;
  const sched = plan === "point_in_time" ? protection.full : protection.schedule;
  el("f-sql-full-kind").value = ["manual", "weekly", "monthly"].includes(sched?.kind)
    ? sched.kind
    : "daily";
  fillTimedSchedule(sched, "f-sql-full-time", "f-sql-weekdays", "f-sql-mday");
  el("f-sql-log-interval").value =
    plan === "point_in_time" && protection.log_interval_minutes ? protection.log_interval_minutes : 15;
  updateSqlPlan();
  updateSourceType();

  const dest = job?.destination || { type: "pbs" };
  el("f-dest-type").value = dest.type;
  el("f-backup-id").value = dest.type === "pbs" ? dest.backup_id || "" : "";
  el("f-folder").value = dest.type === "folder" ? dest.path || "" : "";
  backupIdTouched = !!(dest.type === "pbs" && dest.backup_id);
  updateDestType();
  el("f-encrypt").checked = !!job?.encrypted;
  // Compression defaults on (matching the engine) for new jobs and any job
  // saved before the field existed.
  el("f-compress").checked = job?.compress ?? true;
  updateEncryptArea();
  await refreshKeyStatus();

  const s = job?.schedule || { kind: "manual" };
  el("f-schedule-kind").value = s.kind;
  el("f-interval").value = s.kind === "interval" ? s.minutes : 60;
  fillTimedSchedule(s, "f-daily-time", "f-weekdays", "f-mday");
  updateScheduleFields();
  showWizStep(0);
  showView("editor");
}

function gatherSchedule() {
  const k = el("f-schedule-kind").value;
  if (k === "interval") {
    return { kind: "interval", minutes: parseInt(el("f-interval").value, 10) || 30 };
  }
  if (["daily", "weekly", "monthly"].includes(k)) {
    return readTimedSchedule(k, "f-daily-time", "f-weekdays", "f-mday");
  }
  return { kind: "manual" };
}

function gatherSqlSchedule() {
  const k = el("f-sql-full-kind").value;
  if (k === "manual") return { kind: "manual" };
  return readTimedSchedule(k, "f-sql-full-time", "f-sql-weekdays", "f-sql-mday");
}

function gatherSqlProtection() {
  const plan = el("f-sql-plan").value;
  const schedule = gatherSqlSchedule();
  if (plan === "point_in_time") {
    return {
      plan: "point_in_time",
      full: schedule,
      log_interval_minutes: parseInt(el("f-sql-log-interval").value, 10) || 15,
    };
  }
  return { plan, schedule };
}

function gatherSource() {
  if (el("f-source-type").value === "configuration") return {type:"configuration"};
  if (el("f-source-type").value === "sql") {
    const databases = Array.from(el("sql-db-pick").querySelectorAll("input:checked")).map((c) => c.value);
    return {
      type: "sql",
      connection_id: el("f-sql-conn").value,
      databases,
      protection: gatherSqlProtection(),
    };
  }
  return {
    type: "files",
    sources: currentSources,
    excludes: el("f-excludes")
      .value.split("\n")
      .map((s) => s.trim())
      .filter(Boolean),
    change_detection: el("f-change-detection").checked,
  };
}

function gatherDestination() {
  if (el("f-dest-type").value === "folder") {
    return { type: "folder", path: el("f-folder").value.trim() };
  }
  return { type: "pbs", server_id: el("f-pbs-server").value, backup_id: el("f-backup-id").value.trim() };
}

function gatherJob() {
  // Encryption applies to PBS destinations only (folders get a plain .bak).
  const encrypted = el("f-dest-type").value === "pbs" && el("f-encrypt").checked && el("f-source-type").value!=="configuration";
  // SQL jobs schedule themselves from their protection plan; the top-level
  // schedule is used only by file jobs.
  const isSql = el("f-source-type").value === "sql";
  return {
    id: wizJobId,
    name: el("f-name").value.trim(),
    source: gatherSource(),
    destination: gatherDestination(),
    schedule: isSql ? { kind: "manual" } : gatherSchedule(),
    last_run: editing?.last_run ?? null,
    last_status: editing?.last_status ?? null,
    encrypted,
    compress: el("f-compress").checked,
  };
}

async function saveJob() {
  let job;
  try {
    job = gatherJob();
  } catch (msg) {
    return alert(msg);
  }
  if (!job.name) return alert("Name is required");
  if (job.source.type === "files" && !job.source.sources.length) {
    return alert("Add at least one source");
  }
  if (job.source.type === "sql") {
    if (!job.source.connection_id) return alert("Pick a SQL connection");
    if (!job.source.databases.length) return alert("Select at least one database");
  }
  if (job.destination.type === "pbs") {
    if (!job.destination.server_id) return alert("Pick a PBS server (add one in the PBS servers tab)");
    if (!job.destination.backup_id) return alert("Backup id is required");
    if (job.encrypted && !wizKeySet) {
      return alert("Generate or import an encryption key, or turn off encryption.");
    }
  } else if (!job.destination.path) {
    return alert("Folder path is required");
  }
  if (["files","configuration"].includes(job.source.type) && job.destination.type === "folder") {
    return alert("Backing up files to a folder is not supported yet; choose PBS.");
  }
  try {
    if(job.source.type==="configuration") {
      const password=el("f-config-password").value;
      if(!password&&editing?.source?.type!=="configuration")return alert("Enter a recovery password with at least 12 characters.");
      if(password!==el("f-config-password-confirm").value)return alert("Recovery passwords do not match.");
      try {await invoke("save_configuration_job",{job,password:password||null});}finally{el("f-config-password").value="";el("f-config-password-confirm").value="";}
    } else await invoke("save_job", { job });
  } catch (err) {
    return alert("save failed: " + err);
  }
  showView("jobs");
  loadJobs();
}

async function deleteJob(job) {
  if (!confirm(`Delete job "${job.name}"?`)) return;
  try {
    await invoke("delete_job", { id: job.id });
  } catch (err) {
    alert("delete failed: " + err);
  }
  loadJobs();
}

// --- Run / restore output (shared, multi-run) ---------------------------
//
// Several runs (backups and restores) can be in flight at once. Each gets a
// `run` record that buffers its own log and progress; the panel shows one at a
// time and the tab bar swaps between them. A backup run also flips its job
// card's button to "Running..." for its lifetime.

// Append a line to a run's buffered log, updating the panel if it is showing.
function appendRunLog(run, line) {
  run.logText += line + "\n";
  if (run.runId === selectedRunId) {
    const log = el("log");
    log.textContent = run.logText;
    log.scrollTop = log.scrollHeight;
  }
}

// Update a run's progress, reflecting it in the panel if it is showing.
function setRunProgress(run, fraction, label) {
  run.fraction = fraction;
  run.label = label;
  if (run.runId === selectedRunId) {
    el("progress-bar").style.width = `${Math.round(fraction * 100)}%`;
    el("progress-label").textContent = label;
  }
  if (run.jobId) updateCardProgress();
}

// Compact tab label: drop the "Running: " prefix backups use.
function runTabLabel(run) {
  return run.title.replace(/^Running:\s*/, "");
}

function renderRunTabs() {
  const tabs = el("run-tabs");
  tabs.innerHTML = "";
  // The whole switcher (label + tabs) only matters with more than one run.
  el("run-switcher").classList.toggle("hidden", runs.size <= 1);
  for (const run of runs.values()) {
    const state = run.running ? "running" : run.success ? "ok" : "fail";
    const tab = document.createElement("div");
    tab.className =
      "run-tab " + state + (run.runId === selectedRunId ? " active" : "");
    // The whole tab is clickable, so it reads as a button, not just the text.
    tab.title = runTabLabel(run);
    tab.onclick = () => selectRun(run.runId);
    const name = document.createElement("span");
    name.className = "run-tab-name";
    name.textContent = runTabLabel(run);
    tab.append(name);
    // A finished run can be dismissed; a running one stays until it ends.
    if (!run.running) {
      const close = document.createElement("button");
      close.type = "button";
      close.className = "run-tab-close";
      close.textContent = "×";
      close.title = "Close this run";
      close.setAttribute("aria-label", "Close this run");
      close.onclick = (e) => {
        e.stopPropagation();
        closeRun(run.runId);
      };
      tab.append(close);
    }
    tabs.append(tab);
  }
}

// Wire the Stop button to the shown run (only a cancellable, still-running one).
function renderRunStop(run) {
  const stop = el("run-stop");
  if (run.cancellable && run.running) {
    stop.classList.remove("hidden");
    stop.disabled = false;
    stop.onclick = async () => {
      stop.disabled = true;
      appendRunLog(run, "stopping...");
      try {
        await invoke("cancel_job", { id: run.jobId });
      } catch (e) {
        appendRunLog(run, "stop failed: " + e);
        stop.disabled = false;
      }
    };
  } else {
    stop.classList.add("hidden");
  }
}

// Repaint the panel (title, progress, log, stop) from a run's buffered state.
function renderRunPanel() {
  const run = runs.get(selectedRunId);
  if (!run) return;
  el("run-title").textContent = run.title;
  el("progress-bar").style.width = `${Math.round(run.fraction * 100)}%`;
  el("progress-label").textContent = run.label;
  const log = el("log");
  log.textContent = run.logText;
  log.scrollTop = log.scrollHeight;
  renderRunStop(run);
}

function selectRun(runId) {
  selectedRunId = runId;
  renderRunTabs();
  renderRunPanel();
}

// Open the output for a running job (a card's "Running..." button): its live
// stream if this window started it, otherwise a monitor that follows the engine's
// reported progress for a run started in the background.
function viewRun(jobId) {
  el("run").classList.remove("hidden");
  for (const run of runs.values()) {
    if (run.jobId === jobId && run.running) {
      selectRun(run.runId);
      return;
    }
  }
  monitorJob(jobId);
}

// Open a read-only monitor for a run already in progress in the engine. There is
// no live log (this window did not start it), but progress is followed by polling
// and Stop still works.
function monitorJob(jobId) {
  const job = jobsCache.find((j) => j.id === jobId);
  const info = engineRunning.get(jobId);
  const runId = "run-" + ++runSeq;
  const run = {
    runId,
    title: "Running: " + (job ? job.name : jobId),
    jobId,
    cancellable: true,
    monitor: true,
    logText:
      "Monitoring a run already in progress" +
      (info ? " (started " + relativeTime(info.started) + ")" : "") +
      ". A live log is only kept for runs started from this window.\n",
    fraction: info ? info.fraction : 0,
    label: info ? info.message : "running...",
    running: true,
    success: null,
  };
  runs.set(runId, run);
  el("run").classList.remove("hidden");
  selectRun(runId);
}

// Follow each open monitor's progress from the latest engine poll; when its job
// is no longer running, close it out and refresh the cards for the real outcome.
function updateMonitors() {
  for (const run of runs.values()) {
    if (!run.monitor || !run.running) continue;
    const info = engineRunning.get(run.jobId);
    if (info) {
      setRunProgress(run, info.fraction, info.message);
    } else {
      appendRunLog(run, "the run has finished; refreshing the job for its result.");
      finishRun(run, true);
      loadJobs();
    }
  }
}

function closeRun(runId) {
  runs.delete(runId);
  if (selectedRunId === runId) {
    const next = [...runs.keys()].pop() || null;
    if (next) {
      selectRun(next);
    } else {
      selectedRunId = null;
      el("run").classList.add("hidden");
      renderRunTabs();
    }
  } else {
    renderRunTabs();
  }
}

// Mark a run finished: stop its pulse, free the job button, refresh the panel.
function finishRun(run, success) {
  run.running = false;
  run.success = success;
  if (run.jobId) {
    runningJobs.delete(run.jobId);
    // Drop the engine's last-seen entry too so the card flips out of "Running..."
    // at once instead of lingering until the next poll.
    engineRunning.delete(run.jobId);
    refreshJobRunButtons();
    updateCardProgress();
  }
  renderRunTabs();
  if (run.runId === selectedRunId) renderRunStop(run);
}

// A run is in flight if this window started it OR the engine reports it running
// (a scheduled run, or one started from another window).
function isJobRunning(jobId) {
  return runningJobs.has(jobId) || engineRunning.has(jobId);
}

// Set a job card's Run button to its current state: "Run", or "Running..." (a
// link to that run's output) while a run is in flight, by whomever started it.
function setRunButtonState(btn, jobId) {
  if (isJobRunning(jobId)) {
    btn.textContent = "Running...";
    btn.classList.add("running");
    btn.onclick = () => viewRun(jobId);
  } else {
    btn.textContent = "Run";
    btn.classList.remove("running");
    btn.onclick = () => runJobById(jobId);
  }
}

// Refresh every visible Run button (called when a run starts or finishes, and on
// each engine poll).
function refreshJobRunButtons() {
  for (const btn of document.querySelectorAll("[data-job-run]")) {
    setRunButtonState(btn, btn.dataset.jobRun);
  }
}

// Latest live progress for a job: this window's stream if it owns the run, else
// the engine's reported figures (a background run).
function liveInfo(jobId) {
  for (const run of runs.values()) {
    if (run.jobId === jobId && run.running && !run.monitor) {
      return { fraction: run.fraction, message: run.label };
    }
  }
  return engineRunning.get(jobId) || null;
}

// Show or hide the inline progress line on each job card from the latest figures.
function updateCardProgress() {
  for (const btn of document.querySelectorAll("[data-job-run]")) {
    const card = btn.closest(".job-card");
    const row = card && card.querySelector(".job-running");
    if (!row) continue;
    const info = liveInfo(btn.dataset.jobRun);
    if (info) {
      row.classList.remove("hidden");
      card.querySelector(".mini-bar").style.width =
        Math.round((info.fraction || 0) * 100) + "%";
      card.querySelector(".mini-msg").textContent = info.message || "running...";
    } else {
      row.classList.add("hidden");
    }
  }
}

// Poll the engine for in-progress runs and reflect them in the cards (and any
// open monitors). Cheap and silent; a missing engine just leaves the last state.
async function pollRunning() {
  let list;
  try {
    list = await invoke("list_running");
  } catch {
    return;
  }
  engineRunning = new Map(list.map((r) => [r.job_id, r]));
  refreshJobRunButtons();
  updateCardProgress();
  updateMonitors();
}

function startRunningPoll() {
  if (runningPollTimer) return;
  pollRunning();
  runningPollTimer = setInterval(pollRunning, 2500);
}

function streamRun(title, command, args) {
  const runId = "run-" + ++runSeq;
  const cancellable = command === "run_job";
  const run = {
    runId,
    title,
    jobId: cancellable ? args.id : null,
    cancellable,
    logText: "",
    fraction: 0,
    label: "starting...",
    running: true,
    success: null,
  };
  runs.set(runId, run);
  if (run.jobId) {
    runningJobs.add(run.jobId);
    refreshJobRunButtons();
  }
  el("run").classList.remove("hidden");
  selectRun(runId);

  const channel = new Channel();
  channel.onmessage = (reply) => {
    switch (reply.reply) {
      case "accepted":
        appendRunLog(run, "accepted: " + reply.job_id);
        break;
      case "log":
        appendRunLog(run, reply.line);
        break;
      case "progress":
        setRunProgress(run, reply.fraction, reply.message);
        break;
      case "finished":
        setRunProgress(run, reply.success ? 1 : 0, reply.message);
        appendRunLog(run, (reply.success ? "OK: " : "FAILED: ") + reply.message);
        finishRun(run, reply.success);
        loadJobs();
        break;
      case "error":
        appendRunLog(run, "error: " + reply.message);
        break;
    }
  };

  (async () => {
    try {
      await invoke(command, { ...args, onEvent: channel });
    } catch (err) {
      appendRunLog(run, "error: " + err);
      setRunProgress(run, 0, "failed");
      finishRun(run, false);
    }
  })();
}

function runJob(job) {
  streamRun("Running: " + job.name, "run_job", { id: job.id });
}

function runJobById(jobId) {
  const job = jobsCache.find((j) => j.id === jobId);
  if (job) runJob(job);
}

// --- Browse & restore ---------------------------------------------------

let browseJobsCache = [];

async function populateBrowseJobs() {
  let jobs = [];
  try {
    jobs = await invoke("list_jobs");
  } catch (err) {
    /* engine offline; leave empty */
  }
  browseJobsCache = jobs.filter(isBrowsable);
  const sel = el("browse-job");
  sel.innerHTML = "";
  for (const job of browseJobsCache) {
    const opt = document.createElement("option");
    opt.value = job.id;
    opt.textContent = job.name;
    sel.append(opt);
  }
  onBrowseJobChange();
}

function selectedBrowseJob() {
  return browseJobsCache.find((j) => j.id === el("browse-job").value);
}

// Show the database picker only for SQL jobs, populated from the job's databases.
function onBrowseJobChange() {
  const job = selectedBrowseJob();
  const isSql = job?.source?.type === "sql";
  el("browse-db-label").classList.toggle("hidden", !isSql);
  if (isSql) {
    const sel = el("browse-db");
    sel.innerHTML = "";
    for (const db of job.source.databases || []) {
      const opt = document.createElement("option");
      opt.value = db;
      opt.textContent = db;
      sel.append(opt);
    }
  }
}

async function loadSnapshots() {
  const job = selectedBrowseJob();
  if (!job) return alert("Create a job first, then browse its snapshots.");
  if (job.source?.type === "sql") return loadSqlRestore(job);

  el("files-panel").classList.add("hidden");
  const list = el("snapshots-list");
  const spinner = setTimeout(() => {
    list.innerHTML = loadingHtml("loading snapshots...");
  }, 200);
  let snaps;
  try {
    snaps = await invoke("list_snapshots", { jobId: job.id });
  } catch (err) {
    clearTimeout(spinner);
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  clearTimeout(spinner);
  list.innerHTML = "";
  if (!snaps.length) {
    list.innerHTML = '<div class="placeholder">No snapshots in this group yet.</div>';
    return;
  }
  snaps.sort((a, b) => b.backup_time - a.backup_time);
  for (const snap of snaps) {
    const row = document.createElement("div");
    row.className = "snap-row";
    row.innerHTML =
      `<span class="snap-time">${escapeHtml(new Date(snap.backup_time * 1000).toLocaleString())}</span>` +
      `<span class="snap-size muted">${escapeHtml(formatBytes(snap.size))}</span>`;
    row.onclick = () => loadFiles(job.id, snap.backup_time, snap.backup_time);
    list.append(row);
  }
}

// Render a SQL database's restore options: a point-in-time picker (when logs are
// present) plus the list of full restore points. Each option says what it gives.
async function loadSqlRestore(job) {
  const database = el("browse-db").value;
  if (!database) return alert("Pick a database.");
  el("files-panel").classList.add("hidden");
  const list = el("snapshots-list");
  const spinner = setTimeout(() => {
    list.innerHTML = loadingHtml("loading restore points...");
  }, 200);
  let win;
  try {
    win = await invoke("get_sql_restore_window", { jobId: job.id, database });
  } catch (err) {
    clearTimeout(spinner);
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  clearTimeout(spinner);
  list.innerHTML = "";

  if (win.pit_earliest != null && win.pit_latest != null) {
    const earliest = new Date(win.pit_earliest * 1000);
    const latest = new Date(win.pit_latest * 1000);
    const box = document.createElement("div");
    box.className = "pit-box";
    const logSummary =
      win.log_count > 0
        ? ` (${win.log_count} log backup${win.log_count === 1 ? "" : "s"}, ${escapeHtml(formatBytes(win.log_total_size))} total)`
        : "";
    box.innerHTML =
      `<div class="pit-title">Restore to any moment</div>` +
      `<div class="help muted">Recovers the database to the exact second you choose, between ` +
      `${escapeHtml(earliest.toLocaleString())} and ${escapeHtml(latest.toLocaleString())}${logSummary}.</div>`;
    const input = document.createElement("input");
    input.type = "datetime-local";
    input.min = toLocalInput(earliest);
    input.max = toLocalInput(latest);
    input.value = toLocalInput(latest);
    const btn = mkbtn("Restore to this moment", "primary", () => {
      const t = Math.floor(new Date(input.value).getTime() / 1000);
      restoreSqlPit(job.id, database, t);
    });
    const fileBtn = mkbtn("Save to file", "", () => {
      const t = Math.floor(new Date(input.value).getTime() / 1000);
      restoreSqlPitToFile(job.id, database, t);
    });
    fileBtn.title =
      "Write the native .bak plus its .trn log chain and a restore-steps file to a folder";
    const row = document.createElement("div");
    row.className = "actions";
    row.append(input, btn, fileBtn);
    box.append(row);
    list.append(box);
  }

  const head = document.createElement("div");
  head.className = "muted pit-subhead";
  head.textContent = "Or restore the database as it was at a full backup:";
  list.append(head);
  if (!win.full_points.length) {
    list.append(placeholderDiv("No full backups yet."));
    return;
  }
  for (const fp of win.full_points) {
    const row = document.createElement("div");
    row.className = "snap-row";
    row.innerHTML =
      `<span class="snap-time">${escapeHtml(new Date(fp.backup_time * 1000).toLocaleString())}</span>` +
      `<span class="snap-size muted">${escapeHtml(formatBytes(fp.size))}</span>` +
      `<span class="spacer"></span>`;
    const actions = document.createElement("span");
    actions.className = "snap-actions";
    const restoreBtn = mkbtn("Restore to instance", "", () =>
      restoreSqlFull(job.id, database, fp.backup_time),
    );
    const fileBtn = mkbtn("Save to file", "", () =>
      restoreSqlFullToFile(job.id, database, fp.backup_time),
    );
    fileBtn.title =
      "Write this snapshot's native .bak to a folder (no SQL Server needed)";
    actions.append(restoreBtn, fileBtn);
    row.append(actions);
    list.append(row);
  }
}

function placeholderDiv(text) {
  const d = document.createElement("div");
  d.className = "placeholder";
  d.textContent = text;
  return d;
}

// Format a Date as a local "YYYY-MM-DDTHH:MM" for a datetime-local input.
function toLocalInput(d) {
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// Prompt for a SQL restore target: the destination database name and,
// optionally, a different SQL Server instance (a saved connection). Resolves to
// { targetDatabase, targetConnectionId } (targetConnectionId "" = same instance)
// or null if cancelled.
async function promptRestoreTarget(database, defaultName) {
  let conns = [];
  try {
    conns = await invoke("list_sql_connections");
  } catch (err) {
    /* engine offline: leave the list with just "same instance" */
  }
  const sel = el("rtarget-server");
  sel.innerHTML = '<option value="">Same instance (from the backup job)</option>';
  for (const c of conns) {
    const opt = document.createElement("option");
    opt.value = c.id;
    opt.textContent = `${c.name} (${c.server})`;
    sel.appendChild(opt);
  }
  sel.value = "";
  el("rtarget-name").value = defaultName;
  const modal = el("rtarget-modal");
  modal.classList.remove("hidden");
  return new Promise((resolve) => {
    el("rtarget-user").value=""; el("rtarget-pass").value="";
    const done = (result) => {
      modal.classList.add("hidden");
      el("rtarget-pass").value="";
      el("rtarget-ok").onclick = null;
      el("rtarget-cancel").onclick = null;
      resolve(result);
    };
    el("rtarget-ok").onclick = () => {
      const targetDatabase = el("rtarget-name").value.trim();
      if (!targetDatabase) return alert("Enter a database name to restore as.");
      const username=el("rtarget-user").value.trim(), password=el("rtarget-pass").value;
      if(!username || !password) return alert("Enter separate temporary SQL restore administrator credentials.");
      done({ targetDatabase, targetConnectionId: sel.value, restoreCredentials:{auth:{kind:el("rtarget-auth").value,username},password} });
    };
    el("rtarget-cancel").onclick = () => done(null);
  });
}

// Restore a specific full backup via VDI, prompting for the target name/server.
async function restoreSqlFull(jobId, database, backupTime) {
  const t = await promptRestoreTarget(database, database);
  if (!t) return;
  const where = t.targetConnectionId ? " to another server" : "";
  streamRun(`Restoring ${database} as ${t.targetDatabase}${where}`, "restore_sql", {
    jobId,
    database,
    targetDatabase: t.targetDatabase,
    point: { kind: "full", backup_time: backupTime },
    targetConnectionId: t.targetConnectionId || undefined,
    restoreCredentials: t.restoreCredentials,
  });
}

// A UNC network path (\\server\share or //server/share)?
function isUncPath(p) {
  return typeof p === "string" && (p.startsWith("\\\\") || p.startsWith("//"));
}

// Resolve destination credentials for a chosen restore path. Local paths need
// none. For a UNC path the backup service (LocalSystem) may not reach on its own,
// prompt for an account to use. Returns extra invoke args to spread in (possibly
// { destCredentials }), or the string "cancel" to abort the restore.
async function destCredsFor(destination) {
  if (!isUncPath(destination)) return {};
  const r = await promptNetCreds(destination);
  if (r === "cancel") return "cancel";
  return r ? { destCredentials: r } : {};
}

// Show the network-credentials modal for `sharePath`. Resolves to
// { username, password } to use them, null to skip (try as the service account),
// or "cancel" to abort.
function promptNetCreds(sharePath) {
  return new Promise((resolve) => {
    el("netcreds-path").textContent = sharePath;
    el("netcreds-user").value = "";
    el("netcreds-pass").value = "";
    const modal = el("netcreds-modal");
    modal.classList.remove("hidden");
    const done = (result) => {
      modal.classList.add("hidden");
      el("netcreds-ok").onclick = null;
      el("netcreds-skip").onclick = null;
      el("netcreds-cancel").onclick = null;
      resolve(result);
    };
    el("netcreds-ok").onclick = () => {
      const username = el("netcreds-user").value.trim();
      if (!username) return alert("Enter a username, or choose Skip.");
      done({ username, password: el("netcreds-pass").value });
    };
    el("netcreds-skip").onclick = () => done(null);
    el("netcreds-cancel").onclick = () => done("cancel");
  });
}

// Save one full snapshot to a native .bak file in a chosen folder (no SQL Server).
async function restoreSqlFullToFile(jobId, database, backupTime) {
  const dest = await invoke("pick_destination");
  if (!dest) return;
  const creds = await destCredsFor(dest);
  if (creds === "cancel") return;
  const when = new Date(backupTime * 1000).toLocaleString();
  streamRun(`Saving ${database} (${when}) to file`, "restore_sql_to_file", {
    jobId,
    database,
    destination: dest,
    point: { kind: "full", backup_time: backupTime },
    ...creds,
  });
}

// Save a point-in-time chain (the full .bak plus its .trn logs and a restore-steps
// file) to a chosen folder, for a manual restore on any SQL Server.
async function restoreSqlPitToFile(jobId, database, unixTime) {
  const dest = await invoke("pick_destination");
  if (!dest) return;
  const creds = await destCredsFor(dest);
  if (creds === "cancel") return;
  const when = new Date(unixTime * 1000).toLocaleString();
  streamRun(`Saving ${database} chain (to ${when}) to file`, "restore_sql_to_file", {
    jobId,
    database,
    destination: dest,
    point: { kind: "point_in_time", unix_time: unixTime },
    ...creds,
  });
}

// Restore to a point in time (full + log chain, trimmed with STOPAT).
async function restoreSqlPit(jobId, database, unixTime) {
  const when = new Date(unixTime * 1000).toLocaleString();
  const t = await promptRestoreTarget(database, `${database}_pit`);
  if (!t) return;
  const where = t.targetConnectionId ? " to another server" : "";
  streamRun(`Restoring ${database} to ${when}${where}`, "restore_sql", {
    jobId,
    database,
    targetDatabase: t.targetDatabase,
    point: { kind: "point_in_time", unix_time: unixTime },
    targetConnectionId: t.targetConnectionId || undefined,
    restoreCredentials: t.restoreCredentials,
  });
}

async function loadFiles(jobId, backupTime, label) {
  browseJobId = jobId;
  snapshotTime = backupTime;
  el("files-panel").classList.remove("hidden");
  el("files-title").textContent =
    "Files in " + new Date(label * 1000).toLocaleString();
  const list = el("files-list");
  // Only show the spinner if the load is slow, so fast loads don't flash.
  const spinner = setTimeout(() => {
    list.innerHTML = loadingHtml("loading files...");
  }, 200);
  let files;
  try {
    files = await invoke("list_files", { jobId, backupTime });
  } catch (err) {
    clearTimeout(spinner);
    if (snapshotTime !== backupTime) return; // a newer selection superseded this
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  clearTimeout(spinner);
  if (snapshotTime !== backupTime) return; // a newer selection superseded this
  list.innerHTML = "";
  if (!files.length) {
    list.innerHTML = '<div class="muted">no files</div>';
    return;
  }
  for (const file of files) {
    const row = document.createElement("label");
    row.className = "file-row";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.value = file.path;
    const name = document.createElement("span");
    name.textContent = file.path;
    const size = document.createElement("span");
    size.className = "muted";
    size.textContent = formatBytes(file.size);
    row.append(cb, name, size);
    list.append(row);
  }
}

async function doRestore(all) {
  if (!browseJobId || snapshotTime === null) return;
  let files = null;
  if (!all) {
    files = Array.from(el("files-list").querySelectorAll("input:checked")).map((c) => c.value);
    if (!files.length) return alert("Select at least one file, or use Restore all.");
  }
  const destination = await invoke("pick_destination");
  if (!destination) return;
  const creds = await destCredsFor(destination);
  if (creds === "cancel") return;
  streamRun(`Restoring to ${destination}`, "restore", {
    jobId: browseJobId,
    backupTime: snapshotTime,
    files,
    destination,
    ...creds,
  });
}

// --- SQL Servers --------------------------------------------------------

const authModeLabel = { windows_only: "Windows auth", mixed: "Mixed auth", unknown: "" };
const sourceLabel = {
  local_registry: "local",
  browser: "browser",
  network_scan: "network",
  active_directory: "AD",
};

function recoveryBadge(model) {
  const cls = model === "SIMPLE" ? "badge" : "badge badge-ok";
  return `<span class="${cls}">${escapeHtml(model)}</span>`;
}

function topologyLabel(t) {
  if (!t) return "";
  if (t.topology === "failover_cluster_instance") return `FCI (node ${escapeHtml(t.current_node)})`;
  if (t.topology === "availability_group") {
    const pref = t.is_preferred_backup_replica ? " · preferred backup" : "";
    return `Always On ${escapeHtml(t.group_name)} (${escapeHtml(t.role)})${pref}`;
  }
  return "Standalone";
}

// tempdb cannot be backed up; only ONLINE user/system databases get a button.
function renderSqlDatabases(databases) {
  if (!databases || !databases.length) return '<div class="muted">no databases</div>';
  return databases
    .map((db) => {
      const wait =
        db.log_reuse_wait && db.log_reuse_wait !== "NOTHING"
          ? ` · log wait: ${escapeHtml(db.log_reuse_wait)}`
          : "";
      const ag = db.in_availability_group ? " · in AG" : "";
      const sysBadge = db.system ? '<span class="badge">system</span>' : "";
      return (
        `<div class="sql-db"><span class="sql-db-name">${escapeHtml(db.name)}</span>` +
        `${recoveryBadge(db.recovery_model)}${sysBadge}` +
        `<span class="muted">${escapeHtml(db.state)}${ag}${wait}</span></div>`
      );
    })
    .join("");
}

// --- Saved SQL connections ---------------------------------------------

// The saved connection being edited, or null when adding a new one.
let editingSqlConn = null;
let sqlFormId = null;
let sqlCertAccepted = null;
let sqlCertPreview = null;
let sqlCertGeneration = 0;
let sqlCertLoading = false;

function sqlCertificateTarget() {
  const server = el("sqlc-server").value.trim();
  const text = el("sqlc-port").value.trim();
  const port = text ? Number(text) : 1433;
  if (!server || !Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Enter a SQL server and a port between 1 and 65535.");
  return { server, port, key: `${server.toLowerCase()}|${port}` };
}

function renderSqlCertificate() {
  const checked = el("sqlc-trust").checked && !window.pbsgui.ignoreCertificateErrors;
  let target;
  try { target = sqlCertificateTarget(); } catch { target = null; }
  const accepted = checked && target && sqlCertAccepted?.target === target.key;
  el("sqlc-cert-panel").classList.toggle("hidden", !checked);
  el("sqlc-cert-preview").disabled = sqlCertLoading;
  el("sqlc-cert-accept").disabled = !checked || sqlCertLoading || !sqlCertPreview || sqlCertPreview.target !== target?.key || !!accepted;
  el("sqlc-save").disabled = el("sqlc-test").disabled = checked && (!accepted || sqlCertLoading);
  el("sqlc-cert-status").textContent = window.pbsgui.ignoreCertificateErrors ? "Certificate verification is disabled globally in Settings." : accepted ? `Accepted certificate SHA-256: ${sqlCertAccepted.sha256}` : sqlCertLoading ? "Reading the server certificate without logging in…" : "Preview the certificate, then select Accept this certificate before testing or saving.";
}

function resetSqlCertificate() {
  sqlCertGeneration++;
  sqlCertAccepted = sqlCertPreview = null;
  sqlCertLoading = false;
  el("sqlc-cert-details").innerHTML = "";
  renderSqlCertificate();
}

async function previewSqlCertificate() {
  let target;
  try { target = sqlCertificateTarget(); } catch (error) { el("sqlc-cert-status").textContent = error.message; return; }
  const generation = ++sqlCertGeneration;
  sqlCertAccepted = sqlCertPreview = null;
  sqlCertLoading = true;
  el("sqlc-cert-details").innerHTML = "";
  renderSqlCertificate();
  try {
    const certificate = await invoke("preview_sql_certificate", { server: target.server, port: target.port });
    if (generation !== sqlCertGeneration || !el("sqlc-trust").checked) return;
    sqlCertPreview = { ...certificate, target: target.key };
    const rows = [["Server", `${certificate.server}:${certificate.port}`], ["Subject", certificate.subject], ["Issuer", certificate.issuer], ["Valid from", certificate.not_before], ["Valid until", certificate.not_after], ["Names", certificate.dns_names.join(", ")], ["SHA-256", certificate.sha256]];
    el("sqlc-cert-details").innerHTML = `<dl>${rows.map(([name, value]) => `<dt>${escapeHtml(name)}</dt><dd>${escapeHtml(value)}</dd>`).join("")}</dl><details><summary>Certificate PEM</summary><pre>${escapeHtml(certificate.pem)}</pre></details>`;
  } catch (error) {
    if (generation === sqlCertGeneration) el("sqlc-cert-details").textContent = String(error);
  } finally {
    if (generation === sqlCertGeneration) { sqlCertLoading = false; renderSqlCertificate(); }
  }
}

function acceptSqlCertificate() {
  if (!sqlCertPreview || sqlCertLoading || sqlCertPreview.target !== sqlCertificateTarget().key) return;
  sqlCertAccepted = { sha256: sqlCertPreview.sha256, target: sqlCertPreview.target };
  renderSqlCertificate();
}

const sqlAuthHelp = {
  integrated:
    "Connects as the pbsgui service account. As LocalSystem, a remote SQL Server sees the " +
    "computer account (DOMAIN\\HOSTNAME$), so give that a login with sysadmin.",
  windows_account:
    "Connects as this domain account (DOMAIN\\user) using NTLM. The account needs a SQL " +
    "Server login with sysadmin. The pbsgui service stays on LocalSystem.",
  sql_login: "A SQL Server login (the instance must allow mixed-mode authentication).",
};

function needsPassword(kind) {
  return kind === "windows_account" || kind === "sql_login";
}

// Open the connection form, either to edit a saved connection or to add one
// (optionally prefilled from a discovered instance).
function openSqlConnForm(conn, prefill) {
  editingSqlConn = conn || null;
  sqlFormId = conn?.id || createId();
  const src = conn || prefill || {};
  el("sqlc-title").textContent = conn ? `Edit "${conn.name}"` : "Add a SQL connection";
  el("sqlc-name").value = src.name || src.server || "";
  el("sqlc-server").value = src.server || "";
  el("sqlc-port").value = src.port ?? "";
  el("sqlc-auth").value = conn ? conn.auth.kind : "integrated";
  el("sqlc-user").value = conn?.auth.username || "";
  el("sqlc-pass").value = "";
  el("sqlc-fci").checked = !!(conn ? conn.failover_cluster : prefill?.fci);
  el("sqlc-checks").innerHTML = "";
  sqlCertGeneration++;
  sqlCertPreview = null;
  sqlCertLoading = false;
  el("sqlc-trust").checked = !!conn?.trust_server_certificate;
  sqlCertAccepted = conn?.trust_server_certificate ? { ...conn.trust_server_certificate, target: sqlCertificateTarget().key } : null;
  el("sqlc-cert-details").innerHTML = "";
  renderSqlCertificate();
  updateSqlAuthFields();
  window.SqlNative.open(conn);
  el("sqlc-form").classList.remove("hidden");
  el("sqlc-form").scrollIntoView({ behavior: "smooth", block: "start" });
  el("sqlc-name").focus();
}

function closeSqlConnForm() {
  sqlCertGeneration++;
  editingSqlConn = null;
  window.SqlNative.clear();
  el("sqlc-form").classList.add("hidden");
  el("sqlc-pass").value = "";
}

// A password is already stored when editing a connection that used a
// password-based login; leaving the field empty then keeps it.
function sqlPasswordStored() {
  return !!editingSqlConn && needsPassword(editingSqlConn.auth.kind);
}

function updateSqlAuthFields() {
  const kind = el("sqlc-auth").value;
  el("sqlc-auth-help").textContent = sqlAuthHelp[kind] || "";
  el("sqlc-creds").classList.toggle("hidden", !needsPassword(kind));
  el("sqlc-user").placeholder = kind === "windows_account" ? "DOMAIN\\user" : "login name";
  el("sqlc-pass-note").textContent = sqlPasswordStored()
    ? "Leave empty to keep the saved password."
    : "";
}

// Read the form into { connection, secret }, or throw a message to show.
function gatherSqlConnForm(provisioning = false) {
  const name = el("sqlc-name").value.trim();
  const server = el("sqlc-server").value.trim();
  if (!name || !server) throw "Enter a name and a server.";
  const portText = el("sqlc-port").value.trim();
  const port = portText ? parseInt(portText, 10) : null;
  if (portText && !(port >= 1 && port <= 65535)) throw "The port must be between 1 and 65535.";
  const kind = el("sqlc-auth").value;
  let auth = { kind };
  let secret = null;
  if (needsPassword(kind) && !provisioning) {
    const username = el("sqlc-user").value.trim();
    if (!username) throw "Enter a username.";
    auth = { kind, username };
    secret = el("sqlc-pass").value || null;
    if (!secret && !sqlPasswordStored()) throw "Enter a password.";
  }
  const connection = {
    id: editingSqlConn?.id || sqlFormId || createId(),
    name,
    server,
    port,
    auth: provisioning ? {kind:"integrated"} : auth,
    ...window.SqlNative.fields(),
    failover_cluster: el("sqlc-fci").checked,
    relay_agent: editingSqlConn?.relay_agent ?? null,
    trust_server_certificate: null,
  };
  if (el("sqlc-trust").checked) {
    if (!window.pbsgui.ignoreCertificateErrors && (sqlCertLoading || sqlCertAccepted?.target !== sqlCertificateTarget().key)) throw "Preview and explicitly accept the SQL server certificate before testing or saving.";
    if (!sqlCertLoading && sqlCertAccepted?.target === sqlCertificateTarget().key) connection.trust_server_certificate = { sha256: sqlCertAccepted.sha256 };
  }
  return { connection, secret };
}

async function testSqlConnForm() {
  let form;
  try {
    form = gatherSqlConnForm();
  } catch (msg) {
    el("sqlc-checks").innerHTML = `<div class="check-row check-fail">${escapeHtml(msg)}</div>`;
    return;
  }
  const btn = el("sqlc-test");
  btn.disabled = true;
  el("sqlc-checks").innerHTML = loadingHtml("testing...");
  try {
    const checks = await invoke("check_sql", {
      server: form.connection.server,
      port: form.connection.port,
      auth: form.connection.auth,
      password: form.secret,
      // With no new password, test with the one saved for this connection.
      connectionId: form.secret ? null : editingSqlConn?.id || null,
      trustServerCertificate: form.connection.trust_server_certificate,
    });
    el("sqlc-checks").innerHTML = checks.map(renderCheck).join("");
  } catch (err) {
    el("sqlc-checks").innerHTML = renderCheck({
      name: "Test",
      status: "fail",
      detail: String(err),
      hint: null,
    });
  } finally {
    btn.disabled = false;
  }
}

async function submitSqlConnForm(ev) {
  ev.preventDefault();
  let form;
  try {
    form = gatherSqlConnForm();
  } catch (msg) {
    alert(msg);
    return;
  }
  try {
    await invoke("save_sql_connection", form);
  } catch (err) {
    alert("save failed: " + err);
    return;
  }
  closeSqlConnForm();
  loadSqlConnections();
}

// "Save connection" on a discovered instance: open the form prefilled. A
// Failover Cluster Instance runs on one node at a time; mark it so a backup
// that cannot reach it locally is skipped (not failed) on the passive nodes.
function saveSqlConnection(inst) {
  openSqlConnForm(null, {
    server: inst.server,
    port: inst.port ?? null,
    fci: inst.probe?.topology?.topology === "failover_cluster_instance",
  });
}

async function loadSqlConnections() {
  let conns = [];
  const list = el("sql-conns");
  try {
    conns = await invoke("list_sql_connections");
  } catch (err) {
    // Offline engine, or a store the engine refused to load (it then keeps
    // the file read-only and explains how to recover).
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  list.innerHTML = "";
  if (!conns.length) {
    list.innerHTML = '<div class="muted">No saved connections yet.</div>';
    return;
  }
  const authLabel = {
    integrated: "Service account",
    sql_login: "SQL login",
    windows_account: "Windows account",
    azure_ad: "Azure AD",
  };
  for (const conn of conns) {
    const row = document.createElement("div");
    row.className = "job-row";
    const icon = document.createElement("div");
    icon.className = "row-avatar avatar-sql";
    icon.textContent = "SQL";
    const main = document.createElement("div");
    main.className = "job-main";
    const fci = conn.failover_cluster ? ' <span class="badge">FCI</span>' : "";
    const relay = conn.relay_agent
      ? ` <span class="badge">via relay ${escapeHtml(conn.relay_agent)}</span>`
      : "";
    main.innerHTML =
      `<div class="job-name">${escapeHtml(conn.name)}${fci}${relay}</div>` +
      `<div class="job-meta">${escapeHtml(conn.server)} <span class="dot-sep"></span> ` +
      `${escapeHtml(authLabel[conn.auth.kind] || conn.auth.kind)}` +
      `${conn.auth.username ? " " + escapeHtml(conn.auth.username) : ""}</div>`;
    const actions = document.createElement("div");
    actions.className = "job-actions";
    actions.append(
      mkbtn("Edit", "", () => openSqlConnForm(conn)),
      mkbtn("Backup service", "", async () => {
        try {
          const relay_agent=await window.BackupServices.choose(conn.relay_agent);
          if(relay_agent===undefined)return;
          await invoke("save_sql_connection", {
            connection: { ...conn, relay_agent },
            secret: null,
          });
        } catch (err) {
          alert("save failed: " + err);
        }
        loadSqlConnections();
      }),
      mkbtn("Delete", "", async () => {
        if (!confirm(`Delete connection "${conn.name}"?`)) return;
        try {
          await invoke("delete_sql_connection", { id: conn.id });
        } catch (err) {
          alert("delete failed: " + err);
        }
        loadSqlConnections();
      }),
    );
    row.append(icon, main, actions);
    list.append(row);
  }
}

// Show the relay agents configured on this machine (the proxy role) and
// whether each is connected right now. Empty unless this install is a proxy.
async function loadRelayAgents() {
  const host = el("relay-agents");
  if (!host) return;
  let agents = [];
  try {
    agents = await invoke("list_relay_agents");
  } catch (err) {
    /* engine offline */
  }
  host.innerHTML = "";
  if (!agents.length) {
    host.innerHTML =
      '<div class="muted">This machine is not configured as a relay proxy. ' +
      "Run <code>pbsgui-engine relay add-agent &lt;name&gt;</code> to add one.</div>";
    return;
  }
  for (const a of agents) {
    const row = document.createElement("div");
    row.className = "job-row";
    const icon = document.createElement("div");
    icon.className = "row-avatar avatar-sql";
    icon.textContent = a.connected ? "ON" : "--";
    const main = document.createElement("div");
    main.className = "job-main";
    const status = a.connected
      ? `<span class="badge">connected</span> ${escapeHtml(a.host || "")}${
          a.version ? ` <span class="dot-sep"></span> ${escapeHtml(a.version)}` : ""
        }`
      : '<span class="muted">offline (agent not connected)</span>';
    main.innerHTML =
      `<div class="job-name">${escapeHtml(a.name)}</div>` +
      `<div class="job-meta">${status}</div>`;
    row.append(icon, main);
    host.append(row);
  }
}

// --- PBS servers --------------------------------------------------------

let editingPbs = null; // id of the server being edited, or null
let pbsGeneration = 0;
let pbsBusy = false;
let pbsCertificate = null;
let pbsAccepted = null;
let pbsStoredIdentity = null;

function pbsAdvanced() { return el("pbs-advanced-mode").checked; }

function readPbsTarget() {
  let host = el("pbs-host").value.trim();
  if (host.includes("://")) {
    const url = new URL(host);
    if (url.protocol !== "https:" || url.username || url.password || url.pathname !== "/" || url.search || url.hash) throw new Error("Enter a PBS hostname or HTTPS address without credentials or a path.");
    el("pbs-host").value = host = url.hostname.replace(/^\[|\]$/g, "");
    el("pbs-port").value = url.port || "443";
  }
  const authority = host.match(/^\[([^\]]+)\]:(\d+)$/) || host.match(/^([^:]+):(\d+)$/);
  if (authority) { el("pbs-port").value = authority[2]; el("pbs-host").value = host = authority[1]; }
  host = host.replace(/^\[|\]$/g, "");
  const port = Number(el("pbs-port").value);
  if (!host || /[\s/@?#\\]/.test(host) || !Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Enter the server hostname/IP and a port between 1 and 65535.");
  return { host, port, key: JSON.stringify([host.toLowerCase(), port]) };
}

function readPbsSetup() {
  const { host, port } = readPbsTarget();
  const setup = { host, port, username: el("pbs-username").value.trim(), realm: el("pbs-realm").value.trim(), token_name: el("pbs-token-name").value.trim() };
  for (const [name, value] of [["User", setup.username], ["Realm", setup.realm], ["API token name", setup.token_name]]) {
    if (!value || /[\s/!:\\]/.test(value)) throw new Error(`Enter ${name} separately, without whitespace, /, ! or :.`);
  }
  if (setup.realm.includes("@") || setup.token_name.includes("@")) throw new Error("Enter the user, realm and token name in their separate fields.");
  return setup;
}

function pbsIdentityKey(setup) { return JSON.stringify([setup.host.toLowerCase(), setup.port, setup.username, setup.realm, setup.token_name]); }

function pbsDestination() {
  const manual = el("pbs-manual-destination").checked;
  const datastore = el(manual ? "pbs-datastore-manual" : "pbs-datastore").value.trim();
  const namespace = el(manual ? "pbs-namespace-manual" : "pbs-namespace").value.trim().replace(/^\/+|\/+$/g, "");
  if (!datastore || datastore === "." || datastore === ".." || /[\x00-\x1f/\\:]/.test(datastore)) throw new Error("Select a datastore or enter its name manually.");
  if (namespace && (/[\x00-\x1f\\:]/.test(namespace) || namespace.split("/").some((part) => !part || part === "." || part === ".."))) throw new Error("Enter a namespace such as team/project, or leave it blank for root.");
  return { datastore, namespace };
}

function pbsRepository(setup, destination) {
  const host = setup.host.includes(":") ? `[${setup.host}]` : setup.host;
  return `${setup.username}@${setup.realm}!${setup.token_name}@${host}:${setup.port}:${destination.datastore}${destination.namespace ? `/${destination.namespace}` : ""}`;
}

function updatePbsControls() {
  const advanced = pbsAdvanced();
  el("pbs-guided-connection").classList.toggle("hidden", advanced);
  el("pbs-guided-steps").classList.toggle("hidden", advanced);
  el("pbs-advanced-fields").classList.toggle("hidden", !advanced);
  el("pbs-guided-connection").disabled = advanced || pbsBusy;
  el("pbs-guided-steps").disabled = advanced;
  el("pbs-advanced-fields").disabled = !advanced || pbsBusy;
  for (const id of ["pbs-name", "pbs-secret", "pbs-advanced-mode", "pbs-clear", "pbs-datastore", "pbs-namespace", "pbs-manual-destination", "pbs-datastore-manual", "pbs-namespace-manual"]) el(id).disabled = pbsBusy;
  el("pbs-save").textContent = advanced ? "Save server" : "Test and save server";
  el("pbs-destination-pickers").classList.toggle("hidden", el("pbs-manual-destination").checked);
  el("pbs-destination-manual").classList.toggle("hidden", !el("pbs-manual-destination").checked);
  let target, setup, destination;
  try { target = readPbsTarget(); } catch { /* incomplete form */ }
  try { setup = readPbsSetup(); } catch { /* incomplete form */ }
  try { destination = pbsDestination(); } catch { /* incomplete form */ }
  const accepted = window.pbsgui.ignoreCertificateErrors || (!!target && pbsAccepted?.target === target.key);
  const credential = !!el("pbs-secret").value || !!(editingPbs && setup && pbsStoredIdentity === pbsIdentityKey(setup));
  el("pbs-cert-preview").disabled = pbsBusy || !target;
  el("pbs-cert-accept").disabled = pbsBusy || !pbsCertificate || pbsCertificate.target !== target?.key || accepted;
  el("pbs-load-destinations").disabled = pbsBusy || !setup || !accepted || !credential;
  el("pbs-save").disabled = el("pbs-test").disabled = pbsBusy || (!advanced && (!setup || !destination || !accepted || !credential));
  el("pbs-cert-status").textContent = window.pbsgui.ignoreCertificateErrors ? "Certificate verification is disabled globally in Settings." : accepted ? `Accepted SHA-256: ${pbsAccepted.sha256}` : "Preview and accept the server certificate before sending the token.";
  el("pbs-destination-summary").textContent = setup && destination ? `${setup.host}:${setup.port} → ${destination.datastore} / ${destination.namespace || "root namespace"}` : "";
  if (!advanced && setup && destination) {
    el("pbs-repository").value = pbsRepository(setup, destination);
    el("pbs-fingerprint").value = accepted ? pbsAccepted?.sha256 || "" : "";
  }
}

function resetPbsCertificate() {
  pbsGeneration++;
  pbsCertificate = pbsAccepted = null;
  pbsBusy = false;
  el("pbs-cert-details").innerHTML = "";
  el("pbs-datastore").innerHTML = '<option value="">Select a datastore</option>';
  el("pbs-namespace").innerHTML = '<option value="">Root namespace</option>';
  el("pbs-destination-status").textContent = "";
  updatePbsControls();
}

async function previewPbsCertificate() {
  let target;
  try { target = readPbsTarget(); } catch (error) { el("pbs-cert-status").textContent = error.message; return; }
  const generation = ++pbsGeneration;
  pbsCertificate = pbsAccepted = null;
  pbsBusy = true; updatePbsControls();
  el("pbs-cert-status").textContent = "Reading the server certificate without sending credentials…";
  el("pbs-cert-details").innerHTML = "";
  try {
    const cert = await invoke("preview_pbs_certificate", { host: target.host, port: target.port });
    if (generation !== pbsGeneration) return;
    pbsCertificate = { ...cert, target: target.key };
    const rows = [["Server", `${cert.server}:${cert.port}`], ["Subject", cert.subject], ["Issuer", cert.issuer], ["Valid from", cert.not_before], ["Valid until", cert.not_after], ["Names", cert.dns_names.join(", ")], ["SHA-256", cert.sha256]];
    el("pbs-cert-details").innerHTML = `<dl>${rows.map(([name, value]) => `<dt>${escapeHtml(name)}</dt><dd>${escapeHtml(value)}</dd>`).join("")}</dl><details><summary>Certificate PEM</summary><pre>${escapeHtml(cert.pem)}</pre></details>`;
  } catch (error) { if (generation === pbsGeneration) el("pbs-cert-details").textContent = String(error); }
  finally { if (generation === pbsGeneration) { pbsBusy = false; updatePbsControls(); } }
}

function acceptPbsCertificate() {
  if (!pbsCertificate || pbsBusy || pbsCertificate.target !== readPbsTarget().key) return;
  pbsAccepted = { sha256: pbsCertificate.sha256, target: pbsCertificate.target };
  updatePbsControls();
}

async function loadPbsDestinations() {
  let connection, target;
  try {
    connection = readPbsSetup(); target = readPbsTarget();
    if (!window.pbsgui.ignoreCertificateErrors && pbsAccepted?.target !== target.key) throw new Error("Preview and accept this server's certificate first.");
  } catch (error) { el("pbs-destination-status").textContent = error.message; return; }
  const generation = ++pbsGeneration;
  const previousNamespace = el("pbs-namespace").value;
  const datastore = el("pbs-manual-destination").checked ? el("pbs-datastore-manual").value.trim() : el("pbs-datastore").value || null;
  pbsBusy = true; updatePbsControls();
  el("pbs-destination-status").textContent = "Connecting and listing destinations available to this token…";
  try {
    const result = await invoke("browse_pbs", { connection, fingerprint: pbsAccepted?.sha256 || "", secret: el("pbs-secret").value || null, serverId: editingPbs, datastore });
    if (generation !== pbsGeneration) return;
    el("pbs-datastore").innerHTML = result.datastores.map((store) => `<option value="${escapeHtml(store)}">${escapeHtml(store)}</option>`).join("") || '<option value="">No accessible datastores</option>';
    el("pbs-datastore").value = result.selected_datastore || "";
    const namespaces = result.namespaces.length ? result.namespaces : [""];
    el("pbs-namespace").innerHTML = namespaces.map((ns) => `<option value="${escapeHtml(ns)}">${escapeHtml(ns || "Root namespace")}</option>`).join("");
    el("pbs-namespace").value = namespaces.includes(previousNamespace) ? previousNamespace : namespaces[0];
    el("pbs-destination-status").textContent = result.warnings.join(" ") || (result.datastores.length ? "Choose a datastore and namespace, then test and save." : "No destinations are visible to this token. Check its DatastoreBackup permissions, or enter a destination manually.");
  } catch (error) { if (generation === pbsGeneration) el("pbs-destination-status").textContent = String(error); }
  finally { if (generation === pbsGeneration) { pbsBusy = false; updatePbsControls(); } }
}

function gatherPbsForm(requireName = true) {
  const name = el("pbs-name").value.trim();
  if (requireName && !name) throw new Error("Enter a name for this PBS server.");
  let repository = el("pbs-repository").value.trim(), fingerprint = el("pbs-fingerprint").value.trim();
  if (!pbsAdvanced()) {
    const setup = readPbsSetup(), target = readPbsTarget();
    if (!window.pbsgui.ignoreCertificateErrors && pbsAccepted?.target !== target.key) throw new Error("Preview and explicitly accept this PBS server's certificate.");
    repository = pbsRepository(setup, pbsDestination()); fingerprint = pbsAccepted?.sha256 || "";
    if (!el("pbs-secret").value && pbsStoredIdentity !== pbsIdentityKey(setup)) throw new Error("Enter the API token secret for this server and identity.");
  }
  if (!repository || (!fingerprint && !window.pbsgui.ignoreCertificateErrors)) throw new Error("Enter the repository and fingerprint, or use guided setup.");
  const secret = el("pbs-secret").value || null;
  if (!editingPbs && !secret) throw new Error("An API token secret is required for a new server.");
  return { server: { id: editingPbs || createId(), name: name || "PBS", repository, fingerprint }, secret };
}

function resetPbsForm() {
  pbsGeneration++;
  pbsBusy = false; pbsCertificate = pbsAccepted = pbsStoredIdentity = null;
  editingPbs = null;
  el("pbs-name").value = "";
  el("pbs-repository").value = "";
  el("pbs-fingerprint").value = "";
  el("pbs-secret").value = "";
  el("pbs-secret-note").textContent = "";
  el("pbs-advanced-mode").checked = false;
  el("pbs-host").value = el("pbs-username").value = el("pbs-token-name").value = "";
  el("pbs-realm").value = "pbs"; el("pbs-port").value = "8007";
  el("pbs-manual-destination").checked = false;
  el("pbs-datastore-manual").value = el("pbs-namespace-manual").value = "";
  el("pbs-cert-details").innerHTML = "";
  el("pbs-datastore").innerHTML = '<option value="">Select a datastore</option>';
  el("pbs-namespace").innerHTML = '<option value="">Root namespace</option>';
  el("pbs-destination-status").textContent = "";
  updatePbsControls();
}

async function editPbsServer(server) {
  resetPbsForm();
  editingPbs = server.id;
  el("pbs-name").value = server.name;
  el("pbs-repository").value = server.repository;
  el("pbs-fingerprint").value = server.fingerprint;
  el("pbs-secret").value = "";
  el("pbs-secret-note").textContent = "leave blank to keep the saved secret";
  el("pbs-advanced-mode").checked = true;
  const generation = ++pbsGeneration;
  pbsBusy = true; updatePbsControls();
  try {
    const parts = await invoke("parse_pbs_repository", { repository: server.repository });
    if (generation !== pbsGeneration) return;
    for (const [id, value] of Object.entries({ "pbs-host": parts.connection.host, "pbs-port": parts.connection.port, "pbs-username": parts.connection.username, "pbs-realm": parts.connection.realm, "pbs-token-name": parts.connection.token_name })) el(id).value = String(value);
    pbsStoredIdentity = pbsIdentityKey(parts.connection);
    pbsAccepted = { sha256: server.fingerprint, target: readPbsTarget().key };
    el("pbs-datastore").innerHTML = `<option value="${escapeHtml(parts.datastore)}">${escapeHtml(parts.datastore)}</option>`;
    el("pbs-datastore").value = parts.datastore;
    el("pbs-namespace").innerHTML = `<option value="${escapeHtml(parts.namespace || "")}">${escapeHtml(parts.namespace || "Root namespace")}</option>`;
    el("pbs-namespace").value = parts.namespace || "";
    el("pbs-datastore-manual").value = parts.datastore; el("pbs-namespace-manual").value = parts.namespace || "";
    el("pbs-advanced-mode").checked = false;
  } catch { /* Preserve legacy/manual repositories in Advanced mode. */ }
  finally { if (generation === pbsGeneration) { pbsBusy = false; updatePbsControls(); } }
}

async function savePbsServer(event) {
  event.preventDefault();
  if (pbsBusy) return;
  let form;
  try { form = gatherPbsForm(); } catch (error) { alert(error.message); return; }
  const { server, secret } = form;
  const generation = ++pbsGeneration;
  pbsBusy = true; updatePbsControls();
  try {
    if (!pbsAdvanced()) await invoke("test_pbs_server", { server, secret });
    await invoke("save_pbs_server", { server, secret });
  } catch (err) {
    return alert("save failed: " + err);
  } finally { if (generation === pbsGeneration) { pbsBusy = false; updatePbsControls(); } }
  if (generation === pbsGeneration) resetPbsForm();
  loadPbsServers();
}

// Validate the PBS server the form currently describes (typed secret, or stored).
async function testPbsForm() {
  if (pbsBusy) return;
  let form;
  try { form = gatherPbsForm(false); } catch (error) { alert(error.message); return; }
  const { server, secret } = form;
  const generation = ++pbsGeneration;
  const note = el("pbs-test-note");
  note.className = "pbs-status muted";
  note.textContent = "testing...";
  pbsBusy = true; updatePbsControls();
  try {
    const message = await invoke("test_pbs_server", { server, secret });
    if (generation !== pbsGeneration) return;
    note.textContent = message;
    note.className = "pbs-status pbs-ok";
  } catch (err) {
    if (generation === pbsGeneration) { note.textContent = String(err); note.className = "pbs-status pbs-bad"; }
  } finally { if (generation === pbsGeneration) { pbsBusy = false; updatePbsControls(); } }
}

async function loadPbsServers() {
  let servers = [];
  const list = el("pbs-list");
  try {
    servers = await invoke("list_pbs_servers");
  } catch (err) {
    // Offline engine, or a store the engine refused to load (it then keeps
    // the file read-only and explains how to recover).
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
    return;
  }
  list.innerHTML = "";
  if (!servers.length) {
    list.innerHTML = '<div class="placeholder">No PBS servers yet. Add one above.</div>';
    return;
  }
  for (const server of servers) {
    const row = document.createElement("div");
    row.className = "job-row";
    const icon = document.createElement("div");
    // Grey until validated; the icon goes green only when reachable + permitted.
    icon.className = "row-avatar avatar-pbs-checking";
    icon.textContent = "PBS";
    const main = document.createElement("div");
    main.className = "job-main";
    main.innerHTML =
      `<div class="job-name">${escapeHtml(server.name)}</div>` +
      `<div class="job-meta">${escapeHtml(server.repository)}</div>` +
      `<div class="pbs-status muted">checking...</div>`;
    const statusEl = main.querySelector(".pbs-status");
    const actions = document.createElement("div");
    actions.className = "job-actions";
    actions.append(
      mkbtn("Test", "", () => validatePbsServer(server, null, icon, statusEl)),
      mkbtn("Edit", "", () => editPbsServer(server)),
      mkbtn("Delete", "", async () => {
        if (!confirm(`Delete PBS server "${server.name}"?`)) return;
        try {
          await invoke("delete_pbs_server", { id: server.id });
        } catch (err) {
          alert("delete failed: " + err);
        }
        loadPbsServers();
      }),
    );
    row.append(icon, main, actions);
    list.append(row);
    validatePbsServer(server, null, icon, statusEl);
  }
}

// Validate a PBS server (reachable + token holds DatastoreBackup) and reflect the
// result in its avatar/status. `secret` null uses the stored token secret.
async function validatePbsServer(server, secret, icon, statusEl) {
  icon.className = "row-avatar avatar-pbs-checking";
  statusEl.className = "pbs-status muted";
  statusEl.textContent = "checking...";
  try {
    const msg = await invoke("test_pbs_server", { server, secret });
    icon.className = "row-avatar avatar-pbs";
    icon.title = msg;
    statusEl.className = "pbs-status pbs-ok";
    statusEl.textContent = msg;
  } catch (err) {
    icon.className = "row-avatar avatar-pbs-fail";
    icon.title = String(err);
    statusEl.className = "pbs-status pbs-bad";
    statusEl.textContent = String(err);
  }
}

// --- Notifications ---

function updateNotifyFields() {
  el("n-email-fields").classList.toggle("hidden", !el("n-email-enabled").checked);
  el("n-webhook-fields").classList.toggle("hidden", !el("n-webhook-enabled").checked);
}

async function loadNotifications() {
  let view;
  try {
    view = await invoke("get_notifications");
  } catch (err) {
    return; // engine offline; leave the form at its defaults
  }
  const s = view.settings;
  el("n-on-failure").checked = !!s.on_failure;
  el("n-on-success").checked = !!s.on_success;
  el("n-on-stall").checked = s.on_stall !== false; // default on
  el("n-email-enabled").checked = !!s.email.enabled;
  el("n-email-host").value = s.email.host || "";
  el("n-email-port").value = s.email.port || 587;
  el("n-email-security").value = s.email.security || "starttls";
  el("n-email-username").value = s.email.username || "";
  el("n-email-from").value = s.email.from || "";
  el("n-email-to").value = (s.email.to || []).join("\n");
  el("n-email-password").value = "";
  el("n-email-password-note").textContent = view.has_smtp_password
    ? "A password is stored; leave blank to keep it."
    : "";
  el("n-webhook-enabled").checked = !!s.webhook.enabled;
  el("n-webhook-url").value = "";
  el("n-webhook-url-note").textContent = view.has_webhook_url
    ? "A URL is stored; leave blank to keep it."
    : "";
  updateNotifyFields();
}

function gatherNotifications() {
  return {
    on_failure: el("n-on-failure").checked,
    on_success: el("n-on-success").checked,
    on_stall: el("n-on-stall").checked,
    email: {
      enabled: el("n-email-enabled").checked,
      host: el("n-email-host").value.trim(),
      port: parseInt(el("n-email-port").value, 10) || 587,
      security: el("n-email-security").value,
      username: el("n-email-username").value.trim(),
      from: el("n-email-from").value.trim(),
      to: el("n-email-to")
        .value.split("\n")
        .map((s) => s.trim())
        .filter(Boolean),
    },
    webhook: {
      enabled: el("n-webhook-enabled").checked,
    },
  };
}

async function saveNotifications(e) {
  e.preventDefault();
  const settings = gatherNotifications();
  // Empty secret field = keep the stored one (send null, not "").
  const smtpPassword = el("n-email-password").value || null;
  const webhookUrl = el("n-webhook-url").value.trim() || null;
  try {
    await invoke("save_notifications", { settings, smtpPassword, webhookUrl });
  } catch (err) {
    return alert("save failed: " + err);
  }
  loadNotifications();
}

async function testNotificationChannel(channel) {
  try {
    const message = await invoke("test_notification", { channel });
    alert("Test sent: " + message);
  } catch (err) {
    alert("Test failed: " + err);
  }
}

function updateMetricsFields() {
  const mode = el("m-mode").value;
  el("m-endpoint-fields").classList.toggle("hidden", mode !== "endpoint");
  el("m-textfile-fields").classList.toggle("hidden", mode !== "textfile");
}

async function loadMetrics() {
  let s;
  try {
    s = await invoke("get_metrics");
  } catch (err) {
    return; // engine offline; leave defaults
  }
  el("m-mode").value = s.mode || "off";
  el("m-bind").value = s.bind || "127.0.0.1";
  el("m-port").value = s.port || 9654;
  el("m-textfile-dir").value = s.textfile_dir || "";
  updateMetricsFields();
}

async function saveMetrics(e) {
  e.preventDefault();
  const settings = {
    mode: el("m-mode").value,
    bind: el("m-bind").value.trim() || "127.0.0.1",
    port: parseInt(el("m-port").value, 10) || 9654,
    textfile_dir: el("m-textfile-dir").value.trim(),
  };
  if (settings.mode === "textfile" && !settings.textfile_dir) {
    return alert("Set the textfile directory for textfile mode.");
  }
  try {
    await invoke("save_metrics", { settings });
  } catch (err) {
    return alert("save failed: " + err);
  }
  loadMetrics();
}

function renderSqlInstanceCard(inst, card) {
  const badges = [`<span class="badge">${escapeHtml(sourceLabel[inst.source] || inst.source)}</span>`];
  if (inst.port) badges.push(`<span class="badge">tcp ${inst.port}</span>`);
  const auth = authModeLabel[inst.auth_mode];
  if (auth) badges.push(`<span class="badge">${escapeHtml(auth)}</span>`);
  if (inst.clustered) badges.push('<span class="badge">clustered</span>');
  if (inst.tcp_enabled === false) badges.push('<span class="badge badge-warn">TCP/IP off</span>');

  let body;
  if (inst.probe) {
    body =
      `<div class="sql-meta muted">${escapeHtml(topologyLabel(inst.probe.topology))} · ` +
      `${escapeHtml(inst.probe.edition)} · ${escapeHtml(inst.probe.product_version)}</div>` +
      `<div class="sql-dbs">${renderSqlDatabases(inst.probe.databases)}</div>`;
  } else if (inst.probe_error) {
    body = `<div class="sql-meta placeholder">unreachable: ${escapeHtml(inst.probe_error)}</div>`;
  } else if (inst.tcp_enabled === false) {
    body =
      '<div class="sql-meta placeholder">TCP/IP is disabled on this instance. Enable it in ' +
      "SQL Server Configuration Manager and restart the service before probing.</div>";
  } else {
    body = '<div class="sql-meta muted">not yet probed</div>';
  }

  const checksHtml = inst.checks
    ? `<div class="sql-checks">${inst.checks.map(renderCheck).join("")}</div>`
    : "";

  // A network-discovered (remote) instance can be probed from here, but VDI backup
  // runs on the SQL Server host, so it needs pbsgui installed on that machine.
  const remote = inst.source !== "local_registry";
  const nudge = remote
    ? `<div class="install-nudge">Remote server: install pbsgui on <b>${escapeHtml(inst.host)}</b> to back it up. ` +
      `Backups stream over VDI on the SQL Server host, so they run there, not from this machine.</div>`
    : "";

  card.innerHTML =
    `<div class="sql-head"><span class="sql-server">${escapeHtml(inst.server)}</span>` +
    badges.join("") +
    '<span class="spacer"></span>' +
    `<button type="button" class="sql-save-btn">Save connection</button>` +
    `<button type="button" class="sql-check-btn">Check</button>` +
    `<button type="button" class="sql-probe-btn">${inst.probe ? "Re-probe" : "Probe"}</button>` +
    `</div><div class="sql-meta muted">instance: ${escapeHtml(inst.instance_name)}</div>` +
    nudge +
    body +
    checksHtml;
  card.querySelector(".sql-probe-btn").onclick = () => probeInstance(inst, card);
  card.querySelector(".sql-check-btn").onclick = () => checkInstance(inst, card);
  card.querySelector(".sql-save-btn").onclick = () => saveSqlConnection(inst);
}

function renderCheck(c) {
  const glyph = { ok: "✓", warn: "!", fail: "✗" }[c.status] || "•";
  const hint = c.hint ? `<div class="check-hint">${escapeHtml(c.hint)}</div>` : "";
  return (
    `<div class="check check-${escapeHtml(c.status)}"><span class="check-glyph">${glyph}</span>` +
    `<div class="check-body"><span class="check-name">${escapeHtml(c.name)}</span> ` +
    `<span class="muted">${escapeHtml(c.detail)}</span>${hint}</div></div>`
  );
}

// Run readiness checks (connectivity, login, sysadmin) against an instance.
async function checkInstance(inst, card) {
  const btn = card.querySelector(".sql-check-btn");
  btn.disabled = true;
  btn.textContent = "checking...";
  try {
    inst.checks = await invoke("check_sql", {
      server: inst.server,
      port: inst.port ?? null,
      auth: { kind: "integrated" },
      password: null,
    });
  } catch (err) {
    inst.checks = [{ name: "Check", status: "fail", detail: String(err), hint: null }];
  }
  renderSqlInstanceCard(inst, card);
}

// Probe an instance with the engine's service identity (integrated auth), the
// common on-host case. Credentialed connect (SQL / explicit Windows) follows.
async function probeInstance(inst, card) {
  const btn = card.querySelector(".sql-probe-btn");
  btn.disabled = true;
  btn.textContent = "probing...";
  try {
    inst.probe = await invoke("probe_sql", {
      server: inst.server,
      port: inst.port ?? null,
      auth: { kind: "integrated" },
      password: null,
    });
    inst.probe_error = null;
  } catch (err) {
    inst.probe_error = String(err);
    inst.probe = null;
  }
  renderSqlInstanceCard(inst, card);
}

function renderSqlInstances(instances) {
  const list = el("sql-list");
  list.innerHTML = "";
  if (!instances.length) {
    list.innerHTML = '<div class="placeholder">No SQL Server instances found.</div>';
    return;
  }
  for (const inst of instances) {
    const card = document.createElement("div");
    card.className = "sql-instance";
    renderSqlInstanceCard(inst, card);
    list.append(card);
  }
}

async function discoverSql() {
  const list = el("sql-list");
  const btn = el("discover-sql");
  const includeNetwork = el("sql-search-network").checked;
  const targets = el("sql-targets")
    .value.split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  btn.disabled = true;
  list.innerHTML = loadingHtml(
    includeNetwork ? "discovering local and network instances..." : "discovering SQL Server instances...",
  );
  try {
    const instances = await invoke("discover_sql", { includeNetwork, targets });
    renderSqlInstances(instances);
  } catch (err) {
    list.innerHTML = `<div class="placeholder">error: ${escapeHtml(err)}</div>`;
  } finally {
    btn.disabled = false;
  }
}

// Web-host settings are independent of the backup engine and desktop transport.
let webSettingsSnapshot = null;
let webSettingsBusy = false;
let webSettingsRestarting = false;

function settingsStatus(message, kind = "") {
  el("settings-status").textContent = message;
  el("settings-status").dataset.kind = kind;
}

function settingsControls() {
  for (const id of ["settings-save", "settings-test", "settings-machine", "settings-reload", "settings-restart", "settings-cert-install", "settings-listen", "settings-tls", "settings-session", "settings-url", "settings-restrict", "settings-firewall-enable"]) {
    el(id).disabled = webSettingsBusy || webSettingsRestarting || (!webSettingsSnapshot && id !== "settings-reload");
  }
  const upload = webSettingsSnapshot?.active.enforce_tls && location.protocol === "https:";
  for (const id of ["settings-cert-file", "settings-key-file", "settings-cert-install"]) {
    el(id).disabled = webSettingsBusy || webSettingsRestarting || !upload;
  }
  el("settings-restart").disabled ||= !webSettingsSnapshot?.can_restart || webSettingsSnapshot?.restart_in_progress;
}

function renderWebSettings(view) {
  webSettingsSnapshot = view;
  el("settings-deployment").textContent = `Deployment: ${view.deployment_version || "Unavailable"}`;
  el("settings-firewall-command").value = view.firewall_command || "";
  el("settings-firewall-target").textContent = `Run in elevated PowerShell on ${view.firewall_target || "this PBSGui server"}.`;
  el("settings-reconnect").classList.add("hidden");
  const saved = view.saved;
  el("settings-listen").value = saved.listen;
  el("settings-tls").checked = saved.enforce_tls;
  el("settings-session").value = saved.session_minutes;
  el("settings-url").value = saved.public_url;
  el("settings-restrict").checked = saved.restrict_public_url;
  el("settings-active").textContent = `Running listener: ${view.active.listen}, ${view.active.enforce_tls ? "HTTPS" : "HTTP"}, sessions ${view.active.session_minutes} minutes.`;
  const mode = view.certificate.mode === "machine" ? "Automatic machine certificate" : "Installed certificate";
  const certificateNote = view.certificate.mode === "machine" ? "The automatic identity is generated when TLS starts." : "Fingerprint unavailable. Install a replacement or check the selected pair locally with pbsgui-config.";
  el("settings-cert-summary").textContent = `${mode}\n${view.certificate.fingerprint_sha256 ? `SHA-256: ${view.certificate.fingerprint_sha256}` : certificateNote}`;
  el("settings-cert-help").textContent = view.active.enforce_tls && location.protocol === "https:"
    ? "Choose a matching PEM certificate and private key (up to 256 KiB each). Installing them leaves TLS enforcement unchanged."
    : "Enable TLS, save and restart with the automatic machine certificate before uploading a replacement. Alternatively, install the pair locally with pbsgui-config.";
  el("settings-pending").textContent = view.restart_required
    ? "Saved settings differ from the running interface. Restart to apply them and revoke existing browser sessions."
    : "Saved settings match the running interface. Restarting also revokes existing browser sessions.";
  if (!view.can_restart) el("settings-pending").textContent += " This embedded host must be restarted locally.";
  if (view.last_restart_error) settingsStatus(view.last_restart_error, "error");
  settingsControls();
}

async function settingsWork(action) {
  if (webSettingsBusy || webSettingsRestarting) return;
  webSettingsBusy = true;
  settingsControls();
  try { await action(); }
  catch (error) { settingsStatus(String(error.message || error), "error"); }
  finally { webSettingsBusy = false; settingsControls(); }
}

async function loadWebSettings() {
  await settingsWork(async () => {
    settingsStatus("Loading settings...");
    renderWebSettings(await window.pbsgui.webSettings.get());
    if (!webSettingsSnapshot.last_restart_error) settingsStatus("Settings loaded.");
  });
}

async function saveWebSettings(event) {
  event.preventDefault();
  if (!webSettingsSnapshot) return;
  await settingsWork(async () => {
    const session = Number(el("settings-session").value);
    if (!Number.isInteger(session) || session < 1 || session > 1440) throw new Error("Session timeout must be 1–1440 minutes.");
    const view = await window.pbsgui.webSettings.save({
      revision: webSettingsSnapshot.revision,
      listen: el("settings-listen").value.trim(),
      enforce_tls: el("settings-tls").checked,
      session_minutes: session,
      public_url: el("settings-url").value.trim(),
      restrict_public_url: el("settings-restrict").checked,
    });
    renderWebSettings(view);
    settingsStatus("Settings saved. Restart the web interface to apply them.", "ok");
  });
}

async function installWebCertificate(event) {
  event.preventDefault();
  if (!webSettingsSnapshot) return;
  await settingsWork(async () => {
    try {
      if (!webSettingsSnapshot.active.enforce_tls || location.protocol !== "https:") throw new Error("Certificate uploads require the active HTTPS interface.");
      const certificate = el("settings-cert-file").files[0];
      const key = el("settings-key-file").files[0];
      if (!certificate || !key) throw new Error("Choose both a certificate and a private-key PEM file.");
      if (certificate.size > 256 * 1024 || key.size > 256 * 1024) throw new Error("Each PEM file must be at most 256 KiB.");
      const view = await window.pbsgui.webSettings.installCertificate({
        revision: webSettingsSnapshot.revision,
        certificate_pem: await certificate.text(), private_key_pem: await key.text(),
      });
      renderWebSettings(view);
      settingsStatus("Certificate installed. TLS enforcement is unchanged. Restart to use it.", "ok");
    } finally {
      el("settings-cert-file").value = "";
      el("settings-key-file").value = "";
    }
  });
}

async function selectMachineCertificate() {
  if (!webSettingsSnapshot) return;
  await settingsWork(async () => {
    renderWebSettings(await window.pbsgui.webSettings.useMachineCertificate(webSettingsSnapshot.revision));
    settingsStatus("Automatic machine certificate selected. TLS enforcement is unchanged. Restart to apply.", "ok");
  });
}

function settingsUrl(options, current = location.href) {
  if (options.restrict_public_url) return options.public_url;
  const next = new URL(current);
  const listener = new URL(`http://${options.listen}`);
  next.protocol = options.enforce_tls ? "https:" : "http:";
  if (!["0.0.0.0", "[::]"].includes(listener.hostname)) next.hostname = listener.hostname;
  next.port = options.listen.match(/:(\d+)$/)[1];
  next.pathname = "/";
  next.search = "";
  next.hash = "#settings";
  return next.href;
}

async function restartWebSettings() {
  if (!webSettingsSnapshot) return;
  const plaintext = webSettingsSnapshot.active.enforce_tls && !webSettingsSnapshot.saved.enforce_tls;
  if (!confirm(`Restart the web interface and end all browser sessions?${plaintext ? " The saved configuration uses unencrypted HTTP." : ""}`)) return;
  await settingsWork(async () => {
    const next = settingsUrl(webSettingsSnapshot.saved);
    await window.pbsgui.webSettings.restart(webSettingsSnapshot.revision);
    webSettingsRestarting = true;
    el("settings-next-url").href = next;
    el("settings-next-url").textContent = next;
    el("settings-next-url").onclick = (event) => {
      event.preventDefault();
      const current = new URL(location.href);
      const destination = new URL(next);
      if (destination.origin === current.origin && destination.pathname === current.pathname && destination.search === current.search) location.reload();
      else location.assign(destination.href);
    };
    el("settings-reconnect").classList.remove("hidden");
    settingsStatus("Restart accepted. Open the interface at the address below and sign in again. A self-signed machine certificate may require browser trust.", "ok");
  });
}

async function testWebSettings() {
  await settingsWork(async () => {
    const report = await window.pbsgui.webSettings.test();
    el("settings-checks").innerHTML = report.checks.map((check) => renderCheck({ name: check.name, status: check.passed ? "ok" : "fail", detail: check.detail, hint: null })).join("")
      + report.warnings.map((warning) => `<p class="muted">${escapeHtml(warning)}</p>`).join("");
    settingsStatus("Active listener tests completed. Local checks cannot prove inbound firewall or routing access.");
  });
}

async function copyWebFirewallCommand() {
  const input = el("settings-firewall-command");
  if (!input.value) return;
  try {
    if (globalThis.navigator?.clipboard?.writeText) await navigator.clipboard.writeText(input.value);
    else {
      input.focus(); input.select();
      if (typeof document.execCommand !== "function" || !document.execCommand("copy")) {
        el("settings-firewall-result").textContent = "Command selected. Copy it and run it in elevated PowerShell on this PBSGui server.";
        return;
      }
    }
    el("settings-firewall-result").textContent = "Copied. Run in elevated PowerShell on this PBSGui server.";
  } catch { input.focus(); input.select(); el("settings-firewall-result").textContent = "Command selected. Copy it manually and run it in elevated PowerShell on this PBSGui server."; }
}

async function enableWebFirewall() {
  if (!webSettingsSnapshot) return;
  await settingsWork(async () => {
    const report = await window.pbsgui.webSettings.firewall(webSettingsSnapshot.revision);
    el("settings-firewall-command").value = report.command;
    el("settings-firewall-result").textContent = report.message;
    settingsStatus(report.success ? "Automatic firewall operation completed. Verify inbound access from another machine." : "Automatic firewall operation failed. Copy the displayed command and run it manually on the server.", report.success ? "ok" : "error");
  });
}

window.addEventListener("DOMContentLoaded", async () => {
  const display = el("display-mode");
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const applyDisplay = () => {
    document.documentElement.dataset.theme = display.value === "system" ? (media.matches ? "dark" : "light") : display.value;
  };
  try { display.value = localStorage.getItem("pbsgui-display-mode") || "system"; } catch { /* optional browser storage */ }
  if (!["system", "light", "dark"].includes(display.value)) display.value = "system";
  display.onchange = () => {
    try { localStorage.setItem("pbsgui-display-mode", display.value); } catch { /* optional browser storage */ }
    applyDisplay();
  };
  media.addEventListener("change", applyDisplay);
  window.addEventListener("storage", (event) => {
    if (event.key === "pbsgui-display-mode") {
      display.value = ["system", "light", "dark"].includes(event.newValue) ? event.newValue : "system";
      applyDisplay();
    }
  });
  applyDisplay();
  await window.pbsgui.ready;
  el("tab-jobs").onclick = () => showView("jobs");
  el("tab-browse").onclick = () => {
    showView("browse");
    populateBrowseJobs();
  };
  el("tab-sql").onclick = () => {
    showView("sql");
    loadSqlConnections();
    loadRelayAgents();
  };
  el("tab-services").onclick = () => { showView("services"); window.BackupServices.load(); };
  el("tab-pbs").onclick = () => {
    showView("pbs");
    loadPbsServers();
  };
  el("tab-notify").onclick = () => {
    showView("notify");
    loadNotifications();
    loadMetrics();
  };
  if (window.pbsgui.webSettings) {
    el("tab-settings").classList.remove("hidden");
    el("tab-settings").onclick = () => { showView("settings"); loadWebSettings(); };
    el("settings-reload").onclick = loadWebSettings;
    el("settings-form").onsubmit = saveWebSettings;
    el("settings-cert-form").onsubmit = installWebCertificate;
    el("settings-machine").onclick = selectMachineCertificate;
    el("settings-restart").onclick = restartWebSettings;
    el("settings-test").onclick = testWebSettings;
    el("settings-firewall-copy").onclick = copyWebFirewallCommand;
    el("settings-firewall-enable").onclick = enableWebFirewall;
  }
  el("discover-sql").onclick = discoverSql;
  el("add-sql-conn").onclick = () => openSqlConnForm(null, null);
  el("sqlc-form").onsubmit = submitSqlConnForm;
  el("sqlc-auth").onchange = updateSqlAuthFields;
  el("sqlc-trust").onchange = () => { resetSqlCertificate(); if (el("sqlc-trust").checked) previewSqlCertificate(); };
  el("sqlc-server").addEventListener("input", resetSqlCertificate);
  el("sqlc-port").addEventListener("input", resetSqlCertificate);
  el("sqlc-cert-preview").onclick = previewSqlCertificate;
  el("sqlc-cert-accept").onclick = acceptSqlCertificate;
  el("sqlc-test").onclick = testSqlConnForm;
  el("sqlc-cancel").onclick = closeSqlConnForm;
  el("pbs-form").addEventListener("submit", savePbsServer);
  el("pbs-test").onclick = testPbsForm;
  el("pbs-clear").onclick = resetPbsForm;
  el("pbs-advanced-mode").onchange = updatePbsControls;
  el("pbs-cert-preview").onclick = previewPbsCertificate;
  el("pbs-cert-accept").onclick = acceptPbsCertificate;
  el("pbs-load-destinations").onclick = loadPbsDestinations;
  for (const id of ["pbs-host", "pbs-port"]) el(id).addEventListener("input", resetPbsCertificate);
  for (const id of ["pbs-username", "pbs-realm", "pbs-token-name", "pbs-secret", "pbs-datastore-manual", "pbs-namespace-manual"]) el(id).addEventListener("input", updatePbsControls);
  el("pbs-datastore").onchange = loadPbsDestinations;
  el("pbs-namespace").onchange = updatePbsControls;
  el("pbs-manual-destination").onchange = () => {
    if (el("pbs-manual-destination").checked) {
      if (!el("pbs-datastore-manual").value) el("pbs-datastore-manual").value = el("pbs-datastore").value;
      if (!el("pbs-namespace-manual").value) el("pbs-namespace-manual").value = el("pbs-namespace").value;
    }
    updatePbsControls();
  };
  resetPbsForm();
  el("notify-form").addEventListener("submit", saveNotifications);
  el("n-email-enabled").onchange = updateNotifyFields;
  el("n-webhook-enabled").onchange = updateNotifyFields;
  el("metrics-form").addEventListener("submit", saveMetrics);
  el("m-mode").onchange = updateMetricsFields;
  el("n-test-email").onclick = () => testNotificationChannel("email");
  el("n-test-webhook").onclick = () => testNotificationChannel("webhook");
  el("new-job").onclick = () => openEditor(null);
  el("cancel-edit").onclick = () => {el("f-config-password").value="";el("f-config-password-confirm").value="";showView("jobs");};
  el("wiz-next").onclick = () => showWizStep(wizStep + 1);
  el("wiz-back").onclick = () => showWizStep(wizStep - 1);
  el("wiz-save").onclick = saveJob;
  el("f-source-type").onchange = updateSourceType;
  el("f-sql-plan").onchange = updateSqlPlan;
  el("f-sql-full-kind").onchange = updateSqlPlan;
  el("f-dest-type").onchange = updateDestType;
  el("f-encrypt").onchange = updateEncryptArea;
  el("enc-generate").onclick = generateKey;
  el("enc-import").onclick = () => {
    el("import-modal-key").value = "";
    el("import-modal").classList.remove("hidden");
    el("import-modal-key").focus();
  };
  el("key-modal-copy").onclick = copyKeyToClipboard;
  el("key-modal-close").onclick = () => el("key-modal").classList.add("hidden");
  el("import-modal-ok").onclick = importKey;
  el("import-modal-cancel").onclick = () => el("import-modal").classList.add("hidden");
  el("load-dbs").onclick = loadDatabasesForConn;
  el("pick-folder").onclick = async () => {
    const dir = await invoke("pick_destination");
    if (dir) el("f-folder").value = dir;
  };
  el("add-folders").onclick = async () =>
    renderSources([...currentSources, ...(await invoke("pick_folders"))]);
  el("add-files").onclick = async () =>
    renderSources([...currentSources, ...(await invoke("pick_files"))]);
  el("f-schedule-kind").onchange = updateScheduleFields;
  // Auto-fill the Backup id from the name until the user edits it directly.
  el("f-name").addEventListener("input", () => {
    if (!backupIdTouched) el("f-backup-id").value = slug(el("f-name").value);
    updateGroupPreview();
  });
  el("f-backup-id").addEventListener("input", () => {
    backupIdTouched = true;
    updateGroupPreview();
  });
  el("browse-job").onchange = onBrowseJobChange;
  el("load-snapshots").onclick = loadSnapshots;
  el("restore-all").onclick = () => doRestore(true);
  el("restore-selected").onclick = () => doRestore(false);
  checkEngine();
  setInterval(checkEngine, 5000);
  invoke("build_info")
    .then((v) => (el("build-info").textContent = v))
    .catch(() => {});
  loadJobs();
  const restoreView = () => {
    const view = location.hash.slice(1);
    const tab = el(`tab-${view}`);
    if (tab) tab.click();
    else showView("jobs");
  };
  window.addEventListener("popstate", restoreView);
  window.addEventListener("pbsgui-signed-in", () => { webSettingsRestarting = false; checkEngine(); loadJobs(); restoreView(); });
  restoreView();
  // Keep the jobs list aware of runs in progress, including ones the scheduler
  // started in the background, so opening the app shows a backup still running.
  startRunningPoll();
});
