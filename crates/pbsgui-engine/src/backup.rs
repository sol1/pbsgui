//! Run a backup job. A job pairs a source (files or SQL Server databases) with
//! a destination (a PBS server or a folder); this dispatches the right backend,
//! resolving the saved connections and their secrets, and runs the optional
//! pre/post scripts around it.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use pbs_client::session::{backup_dynamic_reader, BackupStats, SessionParams};
use pbs_client::{BackupProgress, CryptConfig, Repository};
use pbsgui_ipc::{
    FileInfo, Job, JobDestination, JobSource, Reply, RunningJob, SqlAuth, SqlBackupType,
    SqlProtection,
};
use tokio::sync::mpsc::Sender;
use tokio_util::sync::CancellationToken;

use crate::config::unix_now;
use crate::{archive, changedet, connstore, enckey, metrics, notify, secrets, sqlsched};

/// Archive name for a job's filesystem backup (a tar in a dynamic index).
const ARCHIVE_NAME: &str = "files.didx";

/// Stream a `Reply::Progress` at most this often, so a million-chunk backup does
/// not flood the channel; the live metrics gauges update on the same cadence.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);

/// Build a throttled progress reporter for a running backup. It streams a rich
/// status line (percent when a total is known, throughput, dedup, and live
/// compression ratio) as `Reply::Progress`, and feeds the live `/metrics` gauges.
pub(crate) fn progress_reporter(
    events: Sender<Reply>,
    job_id: String,
) -> impl FnMut(&BackupProgress) + Send {
    let started = Instant::now();
    let mut last_emit: Option<Instant> = None;
    move |p: &BackupProgress| {
        let now = Instant::now();
        let due = last_emit.is_none_or(|t| now.duration_since(t) >= PROGRESS_INTERVAL);
        if !due {
            return;
        }
        last_emit = Some(now);
        let secs = now.duration_since(started).as_secs_f64().max(1e-3);
        let throughput = p.bytes_done as f64 / secs;
        metrics::record_progress(&job_id, p, throughput);
        let fraction = if p.total_bytes > 0 {
            (p.bytes_done as f64 / p.total_bytes as f64).min(0.999) as f32
        } else {
            0.0
        };
        let message = format_progress(p, throughput);
        // Record it as the job's latest progress so a GUI polling `running_snapshot`
        // (or attaching later) sees a background run's progress, not just the live
        // event stream.
        set_run_status(&job_id, fraction, &message);
        let _ = events.try_send(Reply::Progress { fraction, message });
    }
}

/// Send a phase status line to the live stream and record it as the job's latest
/// progress, so a freshly opened GUI sees the current phase (e.g. the long initial
/// read of a large database) even for a run the scheduler started.
async fn report_phase(events: &Sender<Reply>, job_id: &str, message: String) {
    set_run_status(job_id, 0.0, &message);
    let _ = events
        .send(Reply::Progress {
            fraction: 0.0,
            message,
        })
        .await;
}

/// A compact human-readable status line for a backup in progress.
fn format_progress(p: &BackupProgress, bytes_per_sec: f64) -> String {
    let mut s = if p.total_bytes > 0 {
        let pct = (p.bytes_done as f64 / p.total_bytes as f64 * 100.0).min(99.9);
        format!(
            "{} / {} ({pct:.0}%)",
            human_bytes(p.bytes_done),
            human_bytes(p.total_bytes)
        )
    } else {
        human_bytes(p.bytes_done)
    };
    let _ = write!(s, " \u{00b7} {}/s", human_bytes(bytes_per_sec as u64));
    if p.chunks > 0 {
        let dedup = p.reused as f64 / p.chunks as f64 * 100.0;
        let _ = write!(s, " \u{00b7} dedup {dedup:.0}%");
    }
    // Compression ratio of the data actually uploaded (plaintext / stored).
    if p.stored_bytes > 0 && p.uploaded_bytes > 0 {
        let ratio = p.uploaded_bytes as f64 / p.stored_bytes as f64;
        let _ = write!(s, " \u{00b7} zstd {ratio:.1}x");
    }
    s
}

/// Format a byte count with a binary unit (KiB/MiB/GiB/TiB), two significant
/// decimals for the larger units.
pub(crate) fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.2} {}", UNITS[u])
    }
}

/// Which backup a SQL job runs on a given trigger. A point-in-time job alternates
/// full (chain-anchoring) and log backups; other plans only ever run a full. A
/// manual "Run" always takes a full.
#[derive(Clone, Copy, Debug)]
pub enum SqlRun {
    Full,
    Log,
}

/// How long a secondary's log backups may find no chain before the run fails.
const NO_CHAIN_ESCALATE_SECS: i64 = 3600;

/// A log run that took a full backup instead (see [`crate::sql::plan`]).
fn run_is_log_but_full(run: SqlRun, taken: SqlBackupType) -> bool {
    matches!(run, SqlRun::Log) && taken == SqlBackupType::Full
}

/// The protection plan as the per-database rules see it (see
/// [`crate::sql::plan::decide`]).
fn plan_kind(protection: &SqlProtection) -> crate::sql::plan::PlanKind {
    use crate::sql::plan::PlanKind;
    match protection {
        SqlProtection::PointInTime { .. } => PlanKind::PointInTime,
        SqlProtection::DailyRestorePoints { .. } => PlanKind::RestorePoints,
        SqlProtection::SecondaryCopy { .. } => PlanKind::SecondaryCopy,
    }
}

/// Jobs with a run currently in progress, mapped to a cancellation token. Lets a
/// manual trigger avoid colliding with a scheduled one (two concurrent backups to
/// the same PBS group lock each other out on the server), and lets a `CancelJob`
/// request abort the in-flight run.
fn running_jobs() -> &'static std::sync::Mutex<std::collections::HashMap<String, CancellationToken>>
{
    static R: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CancellationToken>>,
    > = std::sync::OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Latest progress of an in-flight run, so the GUI can see a backup the scheduler
/// started in the background, not just runs it launched itself.
struct RunStatus {
    started: i64,
    fraction: f32,
    message: String,
}

/// Live status for each in-flight run, keyed by job id. An entry exists exactly
/// while the job's `RunGuard` is alive (created in `try_claim_run`, removed on
/// drop), in lockstep with `running_jobs`.
fn run_status() -> &'static std::sync::Mutex<std::collections::HashMap<String, RunStatus>> {
    static R: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, RunStatus>>> =
        std::sync::OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Update the latest progress for an in-flight run (a no-op once it has ended).
fn set_run_status(job_id: &str, fraction: f32, message: &str) {
    if let Some(s) = run_status().lock().unwrap().get_mut(job_id) {
        s.fraction = fraction;
        message.clone_into(&mut s.message);
    }
}

/// A snapshot of every job with a run in progress (manual or scheduled), with its
/// latest progress. The GUI polls this so a run still going in the background is
/// visible the moment the window is opened.
pub fn running_snapshot() -> Vec<RunningJob> {
    run_status()
        .lock()
        .unwrap()
        .iter()
        .map(|(id, s)| RunningJob {
            job_id: id.clone(),
            started: s.started,
            fraction: s.fraction,
            message: s.message.clone(),
        })
        .collect()
}

/// An RAII claim that a job is running; releases the claim when dropped.
struct RunGuard(String);

impl Drop for RunGuard {
    fn drop(&mut self) {
        running_jobs().lock().unwrap().remove(&self.0);
        run_status().lock().unwrap().remove(&self.0);
    }
}

/// Claim a job as running, returning the guard and a fresh cancellation token, or
/// `None` if a run is already in progress for it.
fn try_claim_run(job_id: &str) -> Option<(RunGuard, CancellationToken)> {
    let mut map = running_jobs().lock().unwrap();
    if map.contains_key(job_id) {
        return None;
    }
    let token = CancellationToken::new();
    map.insert(job_id.to_string(), token.clone());
    run_status().lock().unwrap().insert(
        job_id.to_string(),
        RunStatus {
            started: unix_now(),
            fraction: 0.0,
            message: "starting...".to_string(),
        },
    );
    Some((RunGuard(job_id.to_string()), token))
}

/// Cancel the in-flight run for `job_id`, if any. Returns whether one was running.
/// The run's own guard clears the registry entry when it unwinds.
pub fn cancel_job(job_id: &str) -> bool {
    match running_jobs().lock().unwrap().get(job_id) {
        Some(token) => {
            token.cancel();
            true
        }
        None => false,
    }
}

/// How a run that did not fail ended: its summary, and whether it finished
/// with warnings (skipped files, no VSS snapshot) that deserve a look.
pub struct RunReport {
    pub message: String,
    pub warning: bool,
}

impl RunReport {
    fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            warning: false,
        }
    }

    /// The job's recorded status: `ok`, or `warning: <summary>` (the GUI shows
    /// the summary for a warning, and any other text as a failure).
    pub fn status(&self) -> String {
        if self.warning {
            format!("warning: {}", self.message)
        } else {
            "ok".to_string()
        }
    }
}

/// A finished backup: its summary, the stats if anything was written, and
/// whether it had warnings.
type Outcome = (String, Option<BackupStats>, bool);

/// Run a job (manual trigger: SQL jobs take a full). See [`run_job_kind`].
pub async fn run_job(job: &Job, events: Sender<Reply>) -> anyhow::Result<RunReport> {
    run_job_kind(job, SqlRun::Full, events).await
}

/// Run a job, streaming `Reply::Log`/`Reply::Progress` to `events`. `sql_run`
/// selects full vs log for a SQL point-in-time job (ignored otherwise).
pub async fn run_job_kind(
    job: &Job,
    sql_run: SqlRun,
    events: Sender<Reply>,
) -> anyhow::Result<RunReport> {
    // One run per job at a time: skip (don't fail) if a run is already in flight,
    // so a manual trigger during a scheduled run cannot collide on the PBS group.
    // Held for the whole run; released when `_guard` drops.
    let (_guard, cancel) = match try_claim_run(&job.id) {
        Some(c) => c,
        None => {
            let _ = events
                .send(Reply::Log {
                    line: "a run for this job is already in progress; skipping".to_string(),
                })
                .await;
            return Ok(RunReport::plain("skipped: a run is already in progress"));
        }
    };
    let started = std::time::Instant::now();
    metrics::set_running(&job.id, true);
    // A CancelJob cancels the token: dropping the backup future closes the PBS
    // session without finishing (PBS discards the partial), and the SQL VDI device
    // thread polls the same token to SignalAbort.
    // `biased`: poll the run first so a completion that is already ready is taken
    // rather than dropped in favour of a cancel that became ready at the same time.
    let outcome = tokio::select! {
        biased;
        r = run_inner(job, sql_run, &events, &cancel) => r,
        _ = cancel.cancelled() => Err(anyhow::anyhow!("cancelled by request")),
    };

    // A cancel is user-initiated: report it quietly (no failure notification) but
    // record the attempt so the scheduler does not immediately re-run it. Only when
    // the run did not already finish, though: if it won the race and committed
    // (outcome is Ok), report that success instead of mislabelling a committed
    // backup as cancelled.
    if cancel.is_cancelled() && outcome.is_err() {
        let _ = events
            .send(Reply::Log {
                line: "backup cancelled".to_string(),
            })
            .await;
        if let JobSource::Sql { .. } = job.source {
            let now = unix_now();
            match sql_run {
                SqlRun::Full => sqlsched::record_full_attempt(&job.id, now),
                SqlRun::Log => sqlsched::record_log_attempt(&job.id, now),
            }
        }
        metrics::record_run(
            &job.id,
            metrics::RunResult::Failure,
            started.elapsed().as_secs_f64(),
            None,
        );
        return Ok(RunReport::plain("cancelled"));
    }

    // A successful SQL backup anchors/advances the point-in-time chain timers, so
    // a manual run starts the log cadence just like a scheduled one. A FAILED run
    // records only the attempt timer, so the scheduler waits for the next slot
    // instead of immediately re-running (and storming) a just-failed backup,
    // while the success anchor stays put (logs still need a real full).
    if let JobSource::Sql { .. } = job.source {
        let now = unix_now();
        match (sql_run, outcome.is_ok()) {
            (SqlRun::Full, true) => sqlsched::record_full(&job.id, now),
            (SqlRun::Full, false) => sqlsched::record_full_attempt(&job.id, now),
            (SqlRun::Log, true) => sqlsched::record_log(&job.id, now),
            (SqlRun::Log, false) => sqlsched::record_log_attempt(&job.id, now),
        }
    }

    notify_outcome(job, sql_run, &outcome).await;

    // Feed the metrics exporter: a backup with stats is a success, a stats-less Ok
    // is a skip (no change, or not the preferred replica), an Err is a failure.
    let result = match &outcome {
        Ok((_, Some(_), _)) => metrics::RunResult::Success,
        Ok((_, None, _)) => metrics::RunResult::Skipped,
        Err(_) => metrics::RunResult::Failure,
    };
    let stats = outcome.as_ref().ok().and_then(|(_, s, _)| s.as_ref());
    metrics::record_run(&job.id, result, started.elapsed().as_secs_f64(), stats);

    outcome.map(|(message, _, warning)| RunReport { message, warning })
}

/// Fire notifications for a finished job (best-effort; never affects the result).
async fn notify_outcome(job: &Job, sql_run: SqlRun, outcome: &anyhow::Result<Outcome>) {
    let (success, status, message, stats) = match outcome {
        Ok((message, stats, warning)) => (
            true,
            match (stats.is_some(), warning) {
                (_, true) => "warning",
                (true, false) => "ok",
                (false, false) => "no-change",
            },
            message.clone(),
            stats.as_ref(),
        ),
        Err(e) => (false, "error", format!("{e:#}"), None),
    };
    // Describe what ran so notifications name the backup type and databases.
    let (kind, databases): (&str, &[String]) = match &job.source {
        JobSource::Sql { databases, .. } => (
            match sql_run {
                SqlRun::Full => "full backup",
                SqlRun::Log => "log backup",
            },
            databases,
        ),
        JobSource::Files { .. } => ("file backup", &[]),
    };
    notify::job_finished(notify::JobOutcome {
        job_name: &job.name,
        kind,
        databases,
        success,
        status,
        message: &message,
        stats,
    })
    .await;
}

async fn run_inner(
    job: &Job,
    sql_run: SqlRun,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<Outcome> {
    // Change detection (files source only): skip if nothing changed.
    let fingerprint = match &job.source {
        JobSource::Files {
            sources,
            excludes,
            change_detection: true,
        } => Some(changedet::fingerprint(sources, excludes)?),
        _ => None,
    };
    if let Some(fp) = &fingerprint {
        if changedet::load(&job.id).as_ref() == Some(fp) {
            let _ = events
                .send(Reply::Log {
                    line: "no source changes since last run; skipping backup".to_string(),
                })
                .await;
            return Ok((
                "no changes since last run; skipped".to_string(),
                None,
                false,
            ));
        }
    }

    let (summary, stats, warning) = do_backup(job, sql_run, events, cancel).await?;

    // Record the fingerprint only after a successful backup.
    if let Some(fp) = &fingerprint {
        let _ = changedet::save(&job.id, fp);
    }

    let _ = events
        .send(Reply::Log {
            line: summary.clone(),
        })
        .await;
    Ok((summary, stats, warning))
}

async fn do_backup(
    job: &Job,
    sql_run: SqlRun,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<Outcome> {
    match (&job.source, &job.destination) {
        (
            JobSource::Files {
                sources, excludes, ..
            },
            JobDestination::Pbs {
                server_id,
                backup_id,
            },
        ) => {
            let crypt = enckey::for_job(job)?;
            let (stats, report) =
                backup_files_to_pbs(job, sources, excludes, server_id, backup_id, crypt, events)
                    .await?;
            let mut summary = format!(
                "backed up {}: {} chunks, {} uploaded, {} reused",
                human_bytes(stats.bytes),
                stats.chunks,
                stats.uploaded,
                stats.reused
            );
            if !report.skipped.is_empty() {
                let _ = write!(summary, "; {}", skipped_summary(&report.skipped));
            }
            if !report.warnings.is_empty() {
                let _ = write!(summary, "; {} warning(s)", report.warnings.len());
            }
            let warn = !report.skipped.is_empty() || !report.warnings.is_empty();
            Ok((summary, Some(stats), warn))
        }
        (
            JobSource::Sql {
                connection_id,
                databases,
                protection,
            },
            JobDestination::Pbs {
                server_id,
                backup_id,
            },
        ) => {
            let crypt = enckey::for_job(job)?;
            backup_sql_to_pbs(
                connection_id,
                databases,
                plan_kind(protection),
                sql_run,
                server_id,
                backup_id,
                crypt,
                job.compress,
                &job.id,
                events,
                cancel,
            )
            .await
        }
        (
            JobSource::Sql {
                connection_id,
                databases,
                ..
            },
            JobDestination::Folder { path },
        ) => backup_sql_to_folder(connection_id, databases, path, events)
            .await
            .map(|(m, st)| (m, st, false)),
        (JobSource::Files { .. }, JobDestination::Folder { .. }) => {
            anyhow::bail!("backing up files to a folder is not supported yet")
        }
    }
}

/// The most skipped files listed one by one in a run's log; the rest are
/// counted.
const MAX_SKIPPED_LOGGED: usize = 100;

#[allow(clippy::too_many_arguments)]
async fn backup_files_to_pbs(
    job: &Job,
    sources: &[String],
    excludes: &[String],
    server_id: &str,
    backup_id: &str,
    crypt: Option<CryptConfig>,
    events: &Sender<Reply>,
) -> anyhow::Result<(BackupStats, archive::ArchiveReport)> {
    if sources.is_empty() {
        anyhow::bail!("job has no sources");
    }
    let _ = events
        .send(Reply::Log {
            line: format!("archiving {} source(s)", sources.len()),
        })
        .await;
    report_phase(
        events,
        &job.id,
        format!("scanning {} source(s)...", sources.len()),
    )
    .await;
    // A size estimate for progress; the archive itself streams to PBS, so its
    // final size is not known up front.
    let (scan_sources, scan_excludes) = (sources.to_vec(), excludes.to_vec());
    let total =
        tokio::task::spawn_blocking(move || archive::estimate_size(&scan_sources, &scan_excludes))
            .await
            .unwrap_or(0);

    let params = pbs_session_params(server_id, backup_id, "host", unix_now())?;
    let (reader, catalog_rx, archiver) = start_archiver(sources, excludes, events.clone());
    report_phase(
        events,
        &job.id,
        format!("archiving {} source(s)...", sources.len()),
    )
    .await;
    let upload = backup_dynamic_reader(
        &params,
        ARCHIVE_NAME,
        true,
        job.compress,
        reader,
        total,
        Some(catalog_rx),
        crypt,
        progress_reporter(events.clone(), job.id.clone()),
    )
    .await;
    let archived = archiver
        .await
        .map_err(|e| anyhow::anyhow!("archive task failed: {e}"))?;

    match (archived, upload) {
        (Ok(report), Ok(stats)) => {
            log_report(&report, events);
            Ok((stats, report))
        }
        // The upload stopped first (a PBS error), so the archiver's write
        // failed with a broken pipe: the upload error is the cause.
        (Err(a), Err(u)) if is_broken_pipe(&a) => Err(u.into()),
        (Err(a), _) => Err(a.context("archiving the sources failed")),
        (Ok(_), Err(u)) => Err(u.into()),
    }
}

/// The archive's join handle: the report, or why archiving failed.
type Archiver = tokio::task::JoinHandle<anyhow::Result<archive::ArchiveReport>>;

/// Start archiving `sources` on a blocking thread (inside a VSS snapshot on
/// Windows), streaming the tar through a bounded channel: no temp file. The
/// archiver sends the catalog, then its verdict; the returned reader turns a
/// failed or missing verdict into an error so a partial archive never commits.
fn start_archiver(
    sources: &[String],
    excludes: &[String],
    events: Sender<Reply>,
) -> (
    crate::sql::vdi::ChannelReader,
    tokio::sync::oneshot::Receiver<(String, Vec<u8>)>,
    Archiver,
) {
    let (data_tx, data_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(8);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
    let (catalog_tx, catalog_rx) = tokio::sync::oneshot::channel::<(String, Vec<u8>)>();
    let (sources, excludes) = (sources.to_vec(), excludes.to_vec());
    let archiver = tokio::task::spawn_blocking(move || {
        let log = |line: String| {
            let _ = events.blocking_send(Reply::Log { line });
        };
        let writer = archive::ChannelWriter::new(data_tx);
        let result = archive_sources(&sources, &excludes, writer, &log);
        if let Ok(report) = &result {
            let catalog: Vec<FileInfo> = report
                .entries
                .iter()
                .map(|(path, size)| FileInfo {
                    path: path.clone(),
                    size: *size,
                })
                .collect();
            if let Ok(json) = serde_json::to_vec(&catalog) {
                let _ = catalog_tx.send(("catalog.json.blob".to_string(), json));
            }
        }
        let _ = done_tx.send(result.is_ok());
        result
    });
    let reader = crate::sql::vdi::ChannelReader::with_failure(
        data_rx,
        done_rx,
        "building the file archive failed; refusing to upload a partial archive",
    );
    (reader, catalog_rx, archiver)
}

/// The most skipped files named in a run's summary (its status and
/// notifications); the full list is in the run log.
const MAX_SKIPPED_NAMED: usize = 3;

/// "skipped N file(s) that could not be read: PATH (REASON); ...", naming the
/// first few so a scheduled run's status says which files without the log.
fn skipped_summary(skipped: &[archive::Skipped]) -> String {
    let named: Vec<String> = skipped
        .iter()
        .take(MAX_SKIPPED_NAMED)
        .map(|s| format!("{} ({})", s.path, s.reason))
        .collect();
    let more = skipped.len().saturating_sub(MAX_SKIPPED_NAMED);
    let mut out = format!(
        "skipped {} file(s) that could not be read: {}",
        skipped.len(),
        named.join("; ")
    );
    if more > 0 {
        let _ = write!(out, "; and {more} more (see the run log)");
    }
    out
}

/// Log a finished archive's warnings and skipped files to the run.
fn log_report(report: &archive::ArchiveReport, events: &Sender<Reply>) {
    for w in &report.warnings {
        let _ = events.try_send(Reply::Log {
            line: format!("warning: {w}"),
        });
    }
    for s in report.skipped.iter().take(MAX_SKIPPED_LOGGED) {
        let _ = events.try_send(Reply::Log {
            line: format!("skipped {}: {}", s.path, s.reason),
        });
    }
    if report.skipped.len() > MAX_SKIPPED_LOGGED {
        let _ = events.try_send(Reply::Log {
            line: format!(
                "... and {} more skipped",
                report.skipped.len() - MAX_SKIPPED_LOGGED
            ),
        });
    }
}

fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

/// Archive the sources to `out`, reading local volumes from a VSS snapshot so
/// open and locked files are captured consistently. If the snapshot cannot be
/// made, fall back to live reads (locked files are then skipped) and say so.
#[cfg(windows)]
fn archive_sources(
    sources: &[String],
    excludes: &[String],
    out: archive::ChannelWriter,
    log: &dyn Fn(String),
) -> anyhow::Result<archive::ArchiveReport> {
    use std::path::Path;
    pbsgui_vss::with_com(|| {
        // Network shares cannot be snapshotted here; they are read live.
        let local: Vec<&Path> = sources
            .iter()
            .map(Path::new)
            .filter(|p| {
                let s = p.to_string_lossy();
                !s.starts_with(r"\\") || s.starts_with(r"\\?\")
            })
            .collect();
        let mut warnings = Vec::new();
        let snapshot = if local.is_empty() {
            None
        } else {
            log("creating a VSS snapshot of the source volumes".to_string());
            match pbsgui_vss::VolumeSnapshot::create(&local) {
                Ok(snap) => {
                    warnings.extend(snap.warnings.iter().cloned());
                    Some(snap)
                }
                Err(e) => {
                    warnings.push(format!(
                        "could not create a VSS snapshot, reading files live, so locked files \
                         are skipped: {e:#}"
                    ));
                    None
                }
            }
        };
        let map = |p: &Path| snapshot.as_ref().and_then(|s| s.map(p));
        let result = archive::write_tar(sources, excludes, &map, out);
        if let Some(snap) = snapshot {
            if let Err(e) = snap.complete() {
                warnings.push(format!("finishing the VSS snapshot: {e:#}"));
            }
        }
        result.map(|mut report| {
            report.warnings.splice(0..0, warnings);
            report
        })
    })
}

#[cfg(not(windows))]
fn archive_sources(
    sources: &[String],
    excludes: &[String],
    out: archive::ChannelWriter,
    _log: &dyn Fn(String),
) -> anyhow::Result<archive::ArchiveReport> {
    archive::write_tar(sources, excludes, &|_| None, out)
}

#[allow(clippy::too_many_arguments)]
async fn backup_sql_to_pbs(
    connection_id: &str,
    databases: &[String],
    plan: crate::sql::plan::PlanKind,
    run: SqlRun,
    server_id: &str,
    backup_id: &str,
    crypt: Option<CryptConfig>,
    compress: bool,
    job_id: &str,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<Outcome> {
    use crate::sql::plan::{self, Action, Role};
    if databases.is_empty() {
        anyhow::bail!("no databases selected");
    }
    let (conn, password) = sql_conn_and_password(connection_id)?;

    // Reflect the connect phase in the status rather than leaving it on the
    // generic "starting..." while the SQL handshake and readiness queries run.
    report_phase(events, job_id, "connecting to SQL Server...".to_string()).await;

    // One connection to ask SQL whether this replica should back up each database
    // (Always On preferred-replica gating; standalone databases always proceed).
    // For a Failover Cluster Instance, failing to reach it locally means it is
    // active on another node, so skip rather than fail.
    let mut gate = match crate::sql::probe::connect(
        &conn.server,
        conn.port,
        &conn.auth,
        password.as_deref(),
        conn.trust_server_certificate.as_ref(),
    )
    .await
    {
        Ok(client) => client,
        Err(e) if conn.failover_cluster => {
            let _ = events
                .send(Reply::Log {
                    line: format!(
                        "the failover cluster instance is not active on this node; skipping ({e:#})"
                    ),
                })
                .await;
            return Ok((
                "skipped: the failover cluster instance is not active on this node".to_string(),
                None,
                false,
            ));
        }
        Err(e) => return Err(e),
    };

    let (mut chunks, mut uploaded, mut reused, mut bytes) = (0u64, 0u64, 0u64, 0u64);
    let (mut uploaded_bytes, mut stored_bytes) = (0u64, 0u64);
    let mut backed_up = 0u32;
    // Per-database outcomes: one database's failure must not abandon the rest of
    // the job, a skip (not this replica's turn, SIMPLE recovery) is expected, and
    // a warning is a skip someone should look at. Collect all three so the
    // summary shows exactly what happened.
    let mut skipped: Vec<String> = Vec::new();
    let mut warned: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    // Whether this job has a full from this machine; until it does, a log run on
    // a primary or standalone instance takes a full first.
    let mut local_full = crate::sqlsched::last_full(job_id).is_some();
    for db in databases {
        // What this replica does with the database on this run (see sql::plan
        // for the Always On rules).
        let state = match crate::sql::probe::db_state(&mut gate, db).await {
            Ok(state) => state,
            Err(e) => {
                let reason = format!("[{db}]: {e:#}");
                let _ = events
                    .send(Reply::Log {
                        line: format!("backup FAILED for {reason}"),
                    })
                    .await;
                failed.push(reason);
                continue;
            }
        };
        let (backup_type, db_copy_only) = match plan::decide(plan, run, &state, local_full) {
            Action::Skip(why) => {
                let reason = format!("[{db}]: {why}");
                let _ = events
                    .send(Reply::Log {
                        line: format!("skipping {reason}"),
                    })
                    .await;
                skipped.push(reason);
                continue;
            }
            Action::Backup {
                kind,
                copy_only,
                note,
            } => {
                if let Some(note) = note {
                    let _ = events
                        .send(Reply::Log {
                            line: format!("[{db}]: {note}"),
                        })
                        .await;
                }
                if copy_only
                    && state.role == Role::Secondary
                    && plan != plan::PlanKind::SecondaryCopy
                {
                    let _ = events
                        .send(Reply::Log {
                            line: format!(
                                "[{db}] is an Always On secondary; using a copy-only full"
                            ),
                        })
                        .await;
                }
                (kind, copy_only)
            }
        };
        let (group, archive) = sql_group_and_archive(backup_id, db, backup_type);
        // PBS only allows the backup types vm/ct/host; SQL backups use "host"
        // and stay distinct by their per-database group id (log backups get a
        // separate `-log` group so they do not mix with the fulls).
        let params = match pbs_session_params(server_id, &group, "host", unix_now()) {
            Ok(p) => p,
            Err(e) => {
                let reason = format!("[{db}]: {e:#}");
                let _ = events
                    .send(Reply::Log {
                        line: format!("backup FAILED for {reason}"),
                    })
                    .await;
                failed.push(reason);
                continue;
            }
        };
        let _ = events
            .send(Reply::Log {
                line: format!("backing up [{db}] to PBS (group {group})"),
            })
            .await;
        // Estimate the database's data size up front so progress can show a
        // percentage; a streamed VDI backup has no known total otherwise. The
        // backup stream is roughly the used portion, so this is approximate.
        let total_estimate = crate::sql::probe::data_size_bytes(&mut gate, db)
            .await
            .unwrap_or(0);
        // A large database can read for minutes before the first bytes reach PBS
        // (SQL Server checkpoints and scans the data files first), so show the read
        // phase up front instead of sitting on the generic "starting...". Real
        // byte-progress takes over as soon as chunks start streaming.
        report_phase(events, job_id, format!("reading [{db}] from SQL Server...")).await;
        // A relay-bound connection streams the VDI bytes from the thin agent on
        // the SQL host and does the heavy work here; a local connection runs the
        // device loop in-process. Same statements, gating, and PBS layout.
        let backup_result = match &conn.relay_agent {
            Some(agent) => {
                crate::relay::backup::backup_database_to_pbs(
                    agent,
                    &conn.server,
                    conn.port,
                    &conn.auth,
                    password.as_deref(),
                    conn.trust_server_certificate.as_ref(),
                    db,
                    &params,
                    &archive,
                    crypt.clone(),
                    compress,
                    total_estimate,
                    progress_reporter(events.clone(), job_id.to_string()),
                    cancel.clone(),
                    backup_type,
                    db_copy_only,
                )
                .await
            }
            None => {
                crate::sql::vdi::backup_database_to_pbs(
                    &conn.server,
                    conn.port,
                    &conn.auth,
                    password.as_deref(),
                    conn.trust_server_certificate.as_ref(),
                    db,
                    &params,
                    &archive,
                    crypt.clone(),
                    compress,
                    total_estimate,
                    progress_reporter(events.clone(), job_id.to_string()),
                    cancel.clone(),
                    backup_type,
                    db_copy_only,
                )
                .await
            }
        };
        let stats = match backup_result {
            Ok(stats) => stats,
            Err(e) => {
                // This database failed; the others still run. Successful
                // databases stay committed.
                let message = format!("{e:#}");
                if backup_type == SqlBackupType::Log && plan::is_no_chain_error(&message) {
                    // A secondary cannot start the chain; the primary's next run
                    // does. Elsewhere it was not there a moment ago; the next run
                    // takes a full.
                    let why = if state.role == Role::Secondary {
                        plan::NO_CHAIN_ON_SECONDARY
                    } else {
                        "no full backup starts the log chain; the next run takes a full backup"
                    };
                    // A secondary waits for the primary to start the chain. If
                    // that has not happened within the hour, something is wrong
                    // (no pbsgui or no job on the primary): fail so it is seen.
                    let since = crate::sqlsched::note_no_chain(job_id, db, unix_now());
                    if unix_now() - since >= NO_CHAIN_ESCALATE_SECS {
                        let reason = format!(
                            "[{db}]: log backups have found no full backup to start the log \
                             chain for over an hour. Check that pbsgui runs this job on the \
                             primary replica (see docs/ALWAYS-ON.md)"
                        );
                        let _ = events
                            .send(Reply::Log {
                                line: format!("backup FAILED for {reason}"),
                            })
                            .await;
                        failed.push(reason);
                        continue;
                    }
                    let reason = format!("[{db}]: {why}");
                    let _ = events
                        .send(Reply::Log {
                            line: format!("warning: log backup not possible for {reason}"),
                        })
                        .await;
                    warned.push(reason);
                    continue;
                }
                let reason = format!("[{db}]: {message}");
                let _ = events
                    .send(Reply::Log {
                        line: format!("backup FAILED for {reason}"),
                    })
                    .await;
                failed.push(reason);
                continue;
            }
        };
        crate::sqlsched::clear_no_chain(job_id, db);
        // A full taken in place of a log backup is this job's full here: record
        // it so later log runs back up the log instead of repeating the full.
        if run_is_log_but_full(run, backup_type) {
            crate::sqlsched::record_full(job_id, unix_now());
            local_full = true;
        }
        chunks += stats.chunks;
        uploaded += stats.uploaded;
        reused += stats.reused;
        bytes += stats.bytes;
        uploaded_bytes += stats.uploaded_bytes;
        stored_bytes += stats.stored_bytes;
        backed_up += 1;
    }

    // Any real failure fails the run so notifications fire and a growing-log risk
    // is visible - but the databases that succeeded are already committed to PBS.
    if !failed.is_empty() {
        let prefix = if backed_up > 0 {
            format!("backed up {backed_up}, but ")
        } else {
            String::new()
        };
        anyhow::bail!(
            "{prefix}{} database(s) failed: {}",
            failed.len(),
            failed.join("; ")
        );
    }
    // Nothing failed and nothing ran: everything was skipped (not the preferred
    // replica, or SIMPLE-recovery logs). Report a no-op, not a backup.
    if backed_up == 0 {
        let mut reasons = warned.clone();
        reasons.extend(skipped.iter().cloned());
        let reason = if reasons.is_empty() {
            "no databases selected".to_string()
        } else {
            reasons.join("; ")
        };
        return Ok((format!("skipped: {reason}"), None, !warned.is_empty()));
    }

    let mut summary = format!(
        "backed up {backed_up} database(s) to PBS: {}, {chunks} chunks, {uploaded} uploaded, {reused} reused",
        human_bytes(bytes)
    );
    if stored_bytes > 0 {
        let _ = write!(summary, ", {} stored", human_bytes(stored_bytes));
    }
    if !warned.is_empty() {
        let _ = write!(
            summary,
            "; {} warning(s): {}",
            warned.len(),
            warned.join("; ")
        );
    }
    if !skipped.is_empty() {
        let _ = write!(
            summary,
            "; skipped {}: {}",
            skipped.len(),
            skipped.join(", ")
        );
    }
    // Return the aggregated stats so the run reports "ok" (not "no-change", which
    // only the change-detection skip should give) and notifications carry metrics.
    let stats = BackupStats {
        chunks,
        reused,
        uploaded,
        bytes,
        uploaded_bytes,
        stored_bytes,
        csum: [0u8; 32],
    };
    Ok((summary, Some(stats), !warned.is_empty()))
}

async fn backup_sql_to_folder(
    connection_id: &str,
    databases: &[String],
    path: &str,
    events: &Sender<Reply>,
) -> anyhow::Result<(String, Option<BackupStats>)> {
    // Folder backups are always full native `.bak` files.
    if databases.is_empty() {
        anyhow::bail!("no databases selected");
    }
    let (conn, password) = sql_conn_and_password(connection_id)?;

    let mut total: u64 = 0;
    for db in databases {
        let out = std::path::Path::new(path)
            .join(format!("{}-{}.bak", sanitize(db), unix_now()))
            .display()
            .to_string();
        let _ = events
            .send(Reply::Log {
                line: format!("backing up [{db}] to {out}"),
            })
            .await;
        total += crate::sql::vdi::backup_database_to_file(
            &conn.server,
            conn.port,
            &conn.auth,
            password.as_deref(),
            conn.trust_server_certificate.as_ref(),
            db,
            &out,
        )
        .await?;
    }

    let summary = format!(
        "backed up {} database(s) to {path}: {}",
        databases.len(),
        human_bytes(total)
    );
    let stats = BackupStats {
        chunks: 0,
        reused: 0,
        uploaded: 0,
        bytes: total,
        uploaded_bytes: 0,
        stored_bytes: 0,
        csum: [0u8; 32],
    };
    Ok((summary, Some(stats)))
}

/// Resolve a saved PBS server into session parameters for one snapshot group.
fn pbs_session_params(
    server_id: &str,
    group: &str,
    backup_type: &str,
    backup_time: i64,
) -> anyhow::Result<SessionParams> {
    let server = connstore::pbs_servers()
        .get(server_id)
        .ok_or_else(|| anyhow::anyhow!("no such PBS server"))?;
    let secret = secrets::get(&connstore::pbs_secret_key(server_id))?
        .ok_or_else(|| anyhow::anyhow!("no saved secret for the PBS server"))?;
    let repo: Repository = server.repository.parse()?;
    Ok(SessionParams::from_repository(
        &repo,
        secret,
        &server.fingerprint,
        backup_type,
        group,
        backup_time,
    )?)
}

/// Resolve a saved SQL connection and its password (none for integrated auth).
fn sql_conn_and_password(
    connection_id: &str,
) -> anyhow::Result<(pbsgui_ipc::SqlConnection, Option<String>)> {
    let conn = connstore::sql_connections()
        .get(connection_id)
        .ok_or_else(|| anyhow::anyhow!("no such SQL connection"))?;
    let password = match conn.auth {
        SqlAuth::Integrated => None,
        _ => secrets::get(&connstore::sql_secret_key(connection_id))?,
    };
    Ok((conn, password))
}

/// The PBS snapshot group and archive name for a database in a SQL job. Kept in
/// one place so backup and restore agree on the naming. Log backups land in a
/// separate `-log` group so they do not interleave with the full snapshots;
/// full (and differential, once supported) share the base group.
pub(crate) fn sql_group_and_archive(
    backup_id: &str,
    database: &str,
    backup_type: SqlBackupType,
) -> (String, String) {
    let db = sanitize(database);
    let group = match backup_type {
        SqlBackupType::Log => format!("{backup_id}-{db}-log"),
        _ => format!("{backup_id}-{db}"),
    };
    (group, format!("{db}.didx"))
}

/// Every PBS snapshot group a job will write, with a human description of what
/// lands there. A files job writes its backup id verbatim; a SQL job writes one
/// group per database, plus a `-log` group per database when its plan takes log
/// backups (only point-in-time does). Folder jobs write nothing to PBS.
fn job_pbs_groups(job: &Job) -> Vec<(String, String)> {
    let backup_id = match &job.destination {
        JobDestination::Pbs { backup_id, .. } => backup_id,
        JobDestination::Folder { .. } => return Vec::new(),
    };
    match &job.source {
        JobSource::Files { .. } => vec![(backup_id.clone(), "the file backups".to_string())],
        JobSource::Sql {
            databases,
            protection,
            ..
        } => {
            let logs = matches!(protection, SqlProtection::PointInTime { .. });
            let mut out = Vec::new();
            for db in databases {
                let (full, _) = sql_group_and_archive(backup_id, db, SqlBackupType::Full);
                out.push((full, format!("full backups of [{db}]")));
                if logs {
                    let (log, _) = sql_group_and_archive(backup_id, db, SqlBackupType::Log);
                    out.push((log, format!("log backups of [{db}]")));
                }
            }
            out
        }
    }
}

/// Reject a job whose PBS snapshot groups collide, either internally or with
/// another saved job on the same PBS server. Distinct databases can produce the
/// same group because names are slugged (`My DB` and `My_DB` both become
/// `my_db`) and because the `-log` suffix is a legal name tail (`[sales-log]`'s
/// fulls would share a group with `[sales]`'s logs); interleaved chains would
/// corrupt restore windows and stall detection, so refuse at save time.
pub fn validate_pbs_groups(job: &Job, existing: &[Job]) -> anyhow::Result<()> {
    let server_id = match &job.destination {
        JobDestination::Pbs { server_id, .. } => server_id,
        JobDestination::Folder { .. } => return Ok(()),
    };
    let groups = job_pbs_groups(job);

    let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (group, what) in &groups {
        if let Some(other) = seen.insert(group.as_str(), what.as_str()) {
            anyhow::bail!(
                "snapshot group collision inside this job: {what} and {other} would both \
                 write the PBS group '{group}'; change the backup id or deselect one of them"
            );
        }
    }

    for other in existing.iter().filter(|o| o.id != job.id) {
        match &other.destination {
            JobDestination::Pbs {
                server_id: other_server,
                ..
            } if other_server == server_id => {}
            _ => continue,
        }
        for (ogroup, owhat) in job_pbs_groups(other) {
            if let Some((group, what)) = groups.iter().find(|(g, _)| *g == ogroup) {
                anyhow::bail!(
                    "snapshot group collision: {what} would write the PBS group '{group}', \
                     which job '{}' already uses for {owhat}; pick a different backup id",
                    other.name
                );
            }
        }
    }
    Ok(())
}

/// PBS-safe slug for snapshot groups and archive names.
fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{cancel_job, try_claim_run, validate_pbs_groups};
    use pbsgui_ipc::{Job, JobDestination, JobSource, Schedule, SqlProtection};

    fn sql_job(id: &str, backup_id: &str, databases: &[&str], logs: bool) -> Job {
        let protection = if logs {
            SqlProtection::PointInTime {
                full: Schedule::Manual,
                log_interval_minutes: 15,
            }
        } else {
            SqlProtection::DailyRestorePoints {
                schedule: Schedule::Manual,
            }
        };
        Job {
            id: id.into(),
            name: format!("job {id}"),
            source: JobSource::Sql {
                connection_id: "c".into(),
                databases: databases.iter().map(|s| s.to_string()).collect(),
                protection,
            },
            destination: JobDestination::Pbs {
                server_id: "s".into(),
                backup_id: backup_id.into(),
            },
            schedule: Schedule::Manual,
            last_run: None,
            last_status: None,
            encrypted: false,
            compress: true,
        }
    }

    #[test]
    fn skipped_summary_names_the_first_few() {
        let sk = |p: &str| crate::archive::Skipped {
            path: p.into(),
            reason: "in use".into(),
        };
        assert_eq!(
            super::skipped_summary(&[sk("a")]),
            "skipped 1 file(s) that could not be read: a (in use)"
        );
        let many: Vec<_> = ["a", "b", "c", "d", "e"].into_iter().map(sk).collect();
        assert_eq!(
            super::skipped_summary(&many),
            "skipped 5 file(s) that could not be read: a (in use); b (in use); c (in use); \
             and 2 more (see the run log)"
        );
    }

    #[tokio::test]
    async fn archiver_streams_the_tar_then_the_catalog() {
        use std::io::Read;
        let dir = std::env::temp_dir().join(format!("pbsgui-archiver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("data");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), vec![7u8; 3 << 20]).unwrap();
        std::fs::write(src.join("b.txt"), b"bee").unwrap();
        let sources = vec![src.to_string_lossy().into_owned()];
        let missing = dir.join("missing").to_string_lossy().into_owned();
        let sources = [sources, vec![missing]].concat();

        let (events, mut rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let (mut reader, catalog_rx, archiver) = super::start_archiver(&sources, &[], events);
        let bytes = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            reader.read_to_end(&mut out).map(|_| out)
        })
        .await
        .unwrap()
        .expect("a clean end of stream");
        let report = archiver.await.unwrap().unwrap();

        let mut names: Vec<String> = tar::Archive::new(&bytes[..])
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["data/a.txt", "data/b.txt"]);
        assert_eq!(report.skipped.len(), 1, "the missing source is reported");
        let (name, json) = catalog_rx.await.expect("catalog sent");
        assert_eq!(name, "catalog.json.blob");
        let catalog: Vec<pbsgui_ipc::FileInfo> = serde_json::from_slice(&json).unwrap();
        assert_eq!(catalog.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_collisions_are_rejected() {
        // Distinct database names that slug identically collide within one job.
        let j = sql_job("a", "x", &["My DB", "My_DB"], false);
        let err = validate_pbs_groups(&j, &[]).unwrap_err().to_string();
        assert!(err.contains("'x-my_db'"), "unexpected message: {err}");

        // A database literally named `<other>-log` collides with the other
        // database's log group under a point-in-time plan.
        let j = sql_job("a", "x", &["sales", "sales-log"], true);
        let err = validate_pbs_groups(&j, &[]).unwrap_err().to_string();
        assert!(err.contains("'x-sales-log'"), "unexpected message: {err}");
        // Without log backups there is no log group, so no collision.
        let j = sql_job("a", "x", &["sales", "sales-log"], false);
        assert!(validate_pbs_groups(&j, &[]).is_ok());

        // Two jobs on the same PBS server may not share a group; editing the
        // same job (matching id) is not a collision with itself.
        let a = sql_job("a", "x", &["sales"], false);
        let b = sql_job("b", "x", &["sales"], false);
        let err = validate_pbs_groups(&b, std::slice::from_ref(&a))
            .unwrap_err()
            .to_string();
        assert!(err.contains("job 'job a'"), "unexpected message: {err}");
        assert!(validate_pbs_groups(&a, std::slice::from_ref(&a)).is_ok());

        // A different PBS server is a different namespace entirely.
        let mut c = sql_job("c", "x", &["sales"], false);
        if let JobDestination::Pbs { server_id, .. } = &mut c.destination {
            *server_id = "other".into();
        }
        assert!(validate_pbs_groups(&c, &[a]).is_ok());
    }

    #[test]
    fn run_guard_claims_cancels_and_releases() {
        let job = "test-run-guard-unique-9c1f";
        let (guard, token) = try_claim_run(job).expect("first claim succeeds");
        // A second run for the same job is blocked while the first holds the claim.
        assert!(try_claim_run(job).is_none());
        // Cancelling finds the in-flight run and trips its token.
        assert!(cancel_job(job));
        assert!(token.is_cancelled());
        // Dropping the guard releases the claim so the job can run again.
        drop(guard);
        assert!(!cancel_job(job), "no run in progress once released");
        assert!(try_claim_run(job).is_some());
    }
}
