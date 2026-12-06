//! The rest of `docs/desktop.md` §5, served on the daemon's own socket (T-146).
//!
//! `status.get` and `events.subscribe` need only the [`IpcServer`]; every other method needs the
//! store, the settings document and the inventory, so it lives here and `core::ipc` only keeps
//! the token check and the dispatch (`Methods`). One rule holds for all of them: an answer is
//! built from what this machine actually recorded, and a field nothing recorded is `null`/`-`
//! rather than a plausible guess.
//!
//! [`IpcServer`]: agenthound_core::IpcServer

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use agenthound_core::ipc::Methods;
use agenthound_core::settings::{Document, LogLevel, Preset, Scope, Settings, Sink, config_path};
use agenthound_core::{
    AllowEntry, Event, EventKind, Fidelity, Sensor, SnoozeEntry, Status, Store, Triage,
};
use alert::{
    AgentInfo, AlertEnvelope, AlertSink, Confidence, DeliveryStatus, FileSink, MachineInfo,
    PrivacyLevel, RuleRef, Severity, SlackSink, SubjectInfo, TelegramSink, WebhookSink,
};
use serde_json::{Value, json};

/// §3's backing keys, in the order the settings window renders them.
const SETTING_KEYS: [&str; 22] = [
    "app.autostart",
    "app.locale",
    "app.theme",
    "app.tray",
    "app.log_level",
    "app.config_path",
    "scope.home",
    "scope.projects",
    "scope.extra",
    "detect.preset",
    "detect.shadow_agents",
    "inventory.allow",
    "sensors.high_fidelity",
    "canary.tokens",
    "alerts.sinks",
    "alerts.default_privacy",
    "alerts.digest",
    "alerts.quiet_hours",
    "alerts.heartbeat_url",
    "alerts.no_egress",
    "storage.export_dir",
    "rules.channel",
];

/// §4's badge and §2.1's verdict: an incident is open when the user has not acknowledged it, its
/// snooze window has ended (or never started), and its score puts it at critical/high.
///
/// This is the only definition. `timeline.query`'s `open` flag and the daemon's verdict both ask
/// it, so the strip and the badge cannot disagree (T-177).
pub fn is_open(acknowledged: bool, snoozed_until: Option<i64>, score: u32, now: i64) -> bool {
    !acknowledged && !snoozed_until.is_some_and(|until| until > now) && score >= OPEN_SCORE
}

/// The presentation score at which an incident counts as critical/high (§4).
const OPEN_SCORE: u32 = 60;

/// The incidents §2.1 can call open, kept in memory.
///
/// The run loop asks this while it builds `status.get` every 250 ms, so that path must never read
/// SQLite (§6.9). It is loaded once at start from the `incidents` + `triage` tables, and kept
/// current when a firing is recorded and when `incident.ack`/`incident.snooze` succeed. A snooze
/// window is judged against `now` when the count is asked, so it ends by itself (T-177).
#[derive(Default)]
pub struct OpenIncidents {
    /// incident id → its score and the triage it was last written with.
    entries: BTreeMap<String, (u32, bool, Option<i64>)>,
}

impl OpenIncidents {
    /// What a start begins from: the stored incidents at critical/high, with their triage.
    pub fn load(store: &Store) -> Self {
        let mut entries = BTreeMap::new();
        let stored = match store.incidents() {
            Ok(stored) => stored,
            Err(error) => {
                crate::log_warn!("incidents were not read for the verdict: {error}");
                return Self { entries };
            }
        };
        for incident in stored {
            let score = u32::try_from(incident.score).unwrap_or(0);
            if score < OPEN_SCORE {
                continue;
            }
            let triage = match store.triage(&incident.incident_id) {
                Ok(triage) => triage.unwrap_or_default(),
                Err(error) => {
                    crate::log_warn!("triage for {} was not read: {error}", incident.incident_id);
                    continue;
                }
            };
            entries.insert(
                incident.incident_id,
                (score, triage.acknowledged, triage.snoozed_until),
            );
        }
        Self { entries }
    }

    /// One firing was recorded (`detect_into`): write down what that step already read.
    pub fn record(&mut self, id: &str, score: u32, triage: Triage) {
        if score < OPEN_SCORE {
            self.entries.remove(id);
        } else {
            self.entries.insert(
                id.to_string(),
                (score, triage.acknowledged, triage.snoozed_until),
            );
        }
    }

    /// `incident.ack` succeeded: it stops counting now, not at the next restart.
    pub fn acknowledge(&mut self, id: &str) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.1 = true;
        }
    }

    /// `incident.snooze` succeeded: silence it until its window ends.
    pub fn snooze(&mut self, id: &str, until: i64) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.2 = Some(until);
        }
    }

    pub fn open_count(&self, now: i64) -> usize {
        self.entries
            .values()
            .filter(|(score, acknowledged, snoozed_until)| {
                is_open(*acknowledged, *snoozed_until, *score, now)
            })
            .count()
    }
}

/// State the methods keep for as long as this daemon runs.
///
/// Triage is **not** here: `ack`/`snooze` are decisions the user made, so they live in the
/// store's `triage` table and survive a restart (T-148). A cancelled scan is genuinely
/// session-scoped — the pass it cancels only exists while this process runs. The open-incident
/// set is a cache of that table, never a second opinion on it.
#[derive(Default)]
pub struct ApiState {
    scan_cancel: AtomicBool,
    /// §2.1's verdict input; see [`OpenIncidents`].
    open: Mutex<OpenIncidents>,
    /// `alerts.no_egress`, shared with the run loop's sink gate so the tray's *Cut the cord*
    /// takes effect on the next delivery instead of the next start (T-194).
    no_egress: Arc<AtomicBool>,
    /// When the last `hook.tool_use` arrived (T-206). The run loop drains it and opens §6.4's
    /// session with it, so the hook reaches the loop without the API holding the loop's state.
    hook_open: Mutex<Option<Instant>>,
    /// The rows those hooks stored, waiting for the run loop's next tick (T-214).
    hook_rows: Mutex<Vec<Event>>,
    /// §6.1's allowlist in force (T-220): loaded at start and appended by `allowlist.add`, so the
    /// run loop asks a vector instead of reading SQLite on every finding (§6.9).
    allow: Mutex<Vec<AllowEntry>>,
    /// §6's snoozes (T-222), loaded the same way: a mute that has lapsed is dropped by `until`,
    /// not by anything remembering to end it.
    snooze: Mutex<Vec<SnoozeEntry>>,
    /// `alerts.default_privacy` (T-228): the level an envelope takes when the sink it goes to
    /// chose none of its own. Set at start from the settings the daemon loaded.
    default_privacy: Mutex<PrivacyLevel>,
    /// `detect.preset` (T-230): the depth profile in force. The run loop starts with the settings'
    /// value and follows this one when `settings.set` changes it, so the change needs no restart.
    preset: Mutex<Preset>,
    /// The rule bundle this run loaded (T-232): its source and date, or the refusal that made it
    /// keep the last good one. Set once at start and read by `status.get` and `doctor.report`.
    rules_bundle: Mutex<String>,
    /// T-268: the capabilities this run proved at start. `doctor.report` reads them, so it never
    /// probes again (a probe runs a `/bin/true` self-test).
    capabilities: Mutex<sensors::Capabilities>,
    /// ADR-0012 §2: the sessions this daemon holds now — the wrapper's claims and the pids a
    /// sensor opened. Runtime state on purpose: a pid must not outlive its process in the store.
    sessions: Mutex<Sessions>,
}

/// The two sources of `sessions.list` (ADR-0012 §2), kept apart so a wrapper row always wins the
/// pid it names.
#[derive(Default)]
struct Sessions {
    /// `agenthound run` claimed these, so Agents shows `proxied`.
    wrapper: Vec<WrapperRow>,
    /// The run loop saw an agent binary open these, so Agents shows `direct`.
    sensor: Vec<(u32, String, i64, usize)>,
}

struct WrapperRow {
    id: String,
    pid: u32,
    family: String,
    argv0: String,
    started_at: i64,
}

impl ApiState {
    /// Read the open incidents once, when the run loop starts.
    pub fn load_open(&self, store: &Store) {
        *self.open_incidents() = OpenIncidents::load(store);
    }

    /// Set the cord the sink gate reads. The run loop calls this at start; `settings.set` calls
    /// it again whenever the document changes (T-194).
    /// T-232: what `status.get` and Doctor say about the rule bundle this run is using.
    pub fn set_rules_bundle(&self, words: impl Into<String>) {
        *self
            .rules_bundle
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = words.into();
    }

    /// T-268: set once by the run loop, from the probe it ran at start.
    pub fn set_capabilities(&self, capabilities: sensors::Capabilities) {
        *self
            .capabilities
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = capabilities;
    }

    pub fn capabilities(&self) -> sensors::Capabilities {
        *self
            .capabilities
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn rules_bundle(&self) -> String {
        self.rules_bundle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `session.open`: the wrapper's claim, from the CLI that launched the child.
    pub fn open_session(&self, id: String, pid: u32, family: String, argv0: String) -> String {
        let mut sessions = self.sessions();
        sessions.wrapper.retain(|row| row.id != id);
        sessions.wrapper.push(WrapperRow {
            id: id.clone(),
            pid,
            family,
            argv0,
            started_at: unix_now(),
        });
        id
    }

    /// `session.close`: idempotent, because a wrapper that dies does not get to retry.
    pub fn close_session(&self, id: &str) -> bool {
        let mut sessions = self.sessions();
        let before = sessions.wrapper.len();
        sessions.wrapper.retain(|row| row.id != id);
        sessions.wrapper.len() != before
    }

    /// What the run loop can see this tick (ADR-0012 §2): one row per agent pid.
    pub fn set_sensor_sessions(&self, rows: Vec<(u32, String, i64, usize)>) {
        self.sessions().sensor = rows;
    }

    /// `sessions.list`: wrapper claims first, then the sessions no wrapper owns. A claim whose
    /// pid is gone is dropped here — an interrupted `run` leaves nothing behind.
    pub fn session_rows(&self) -> Vec<serde_json::Value> {
        let mut sessions = self.sessions();
        sessions
            .wrapper
            .retain(|row| std::path::Path::new(&format!("/proc/{}", row.pid)).exists());
        let mut rows: Vec<serde_json::Value> = sessions
            .wrapper
            .iter()
            .map(|row| {
                json!({
                    "id": row.id,
                    "pid": row.pid,
                    "family": row.family,
                    "argv0": row.argv0,
                    "cmdline": proc_cmdline(row.pid),
                    "started_at": row.started_at,
                    "mode": "proxied",
                    "source": "wrapper",
                })
            })
            .collect();
        let claimed: std::collections::HashSet<u32> =
            sessions.wrapper.iter().map(|row| row.pid).collect();
        for (pid, family, started_at, children) in &sessions.sensor {
            if claimed.contains(pid) {
                continue;
            }
            rows.push(json!({
                "id": format!("sensor-{pid}"),
                "pid": pid,
                "family": family,
                "argv0": serde_json::Value::Null,
                "cmdline": proc_cmdline(*pid),
                "started_at": started_at,
                "mode": "direct",
                "source": "sensor",
                // T-282: the agent's own processes folded into this root (Electron helpers).
                "children": children,
            }));
        }
        rows
    }

    pub fn set_no_egress(&self, cut: bool) {
        self.no_egress.store(cut, Ordering::SeqCst);
    }

    pub fn no_egress(&self) -> bool {
        self.no_egress.load(Ordering::SeqCst)
    }

    /// Read §6.1's allowlist once, when the run loop starts.
    pub fn load_allowlist(&self, store: &Store) {
        match store.live_allowlist() {
            Ok(entries) => *self.allow() = entries,
            Err(error) => crate::log_warn!("the allowlist was not read: {error}"),
        }
    }

    fn allow(&self) -> MutexGuard<'_, Vec<AllowEntry>> {
        self.allow
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The entries in force, for a caller that has to decide about a finding.
    pub fn allow_entries(&self) -> Vec<AllowEntry> {
        self.allow().clone()
    }

    /// `allowlist.add` succeeded: the decision applies from the next finding, not the next start.
    pub fn add_allow(&self, entry: AllowEntry) {
        self.allow().push(entry);
    }

    /// T-230: the profile this run should be using; `settings.set` writes it, the loop reads it.
    pub fn set_preset(&self, preset: Preset) {
        *self.preset() = preset;
    }

    pub fn preset(&self) -> MutexGuard<'_, Preset> {
        self.preset
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// §6's default: what an envelope leaves the machine at when its sink chose no level.
    pub fn set_default_privacy(&self, level: PrivacyLevel) {
        *self.default_privacy() = level;
    }

    pub fn default_privacy(&self) -> MutexGuard<'_, PrivacyLevel> {
        self.default_privacy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Read §6's snoozes once, when the run loop starts. The lapsed ones come along and are
    /// filtered by [`ApiState::snoozes`], so the clock decides, not the load.
    pub fn load_snoozes(&self, store: &Store) {
        match store.snoozes() {
            Ok(entries) => *self.snooze() = entries,
            Err(error) => crate::log_warn!("the snoozes were not read: {error}"),
        }
    }

    fn snooze(&self) -> MutexGuard<'_, Vec<SnoozeEntry>> {
        self.snooze
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// §6: the snoozes that still mute something at `now`.
    pub fn snoozes(&self, now: i64) -> Vec<SnoozeEntry> {
        self.snooze()
            .iter()
            .filter(|entry| entry.until > now)
            .cloned()
            .collect()
    }

    /// `snooze.add` succeeded: the mute applies from the next finding, not the next start.
    pub fn add_snooze(&self, entry: SnoozeEntry) {
        self.snooze().push(entry);
    }

    pub fn no_egress_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.no_egress)
    }

    /// Remember that a tool call was reported; the next tick opens §6.4's session with it.
    /// Keep the row a hook stored over the socket (T-214). Detection runs on the loop's tick,
    /// so the row waits here until the loop takes it — otherwise a `hook.tool_use` would be
    /// stored and never fed to the detectors.
    pub fn note_hook_row(&self, event: Event) {
        let mut rows = self
            .hook_rows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        rows.push(event);
    }

    /// The hook rows stored since the last tick, in arrival order.
    pub fn take_hook_rows(&self) -> Vec<Event> {
        std::mem::take(
            &mut *self
                .hook_rows
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub fn note_hook(&self, at: Instant) {
        let mut slot = self
            .hook_open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(slot.map_or(at, |seen| seen.max(at)));
    }

    /// Take the pending hook time, if a tool call arrived since the last tick.
    pub fn take_hook(&self) -> Option<Instant> {
        self.hook_open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn open_count(&self, now: i64) -> usize {
        self.open_incidents().open_count(now)
    }

    pub fn open_incidents(&self) -> MutexGuard<'_, OpenIncidents> {
        self.open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// One process's implementation of §5, built per request so a `settings.set` is visible to the
/// next one without a restart (§3.1 rule 4).
pub struct Api<'a> {
    store: &'a Store,
    status: Status,
    settings: Settings,
    document: Document,
    config: Option<PathBuf>,
    home: Option<PathBuf>,
    base: PathBuf,
    state: &'a ApiState,
}

/// T-230's doctor row: `detect.preset`, and each source the run actually uses. A Strict run on a
/// process without the capability says so here instead of looking privileged (§6.9).
fn profile_report(status: &Status, preset: Preset) -> Value {
    let profile = if status.profile.is_empty() {
        crate::profile_name(preset).to_string()
    } else {
        status.profile.clone()
    };
    let sources = if status.sources.is_empty() {
        crate::profile_sources(preset, sensors::Capabilities::probe())
    } else {
        status.sources.clone()
    };
    json!({
        "id": "profile",
        "fidelity": profile.clone(),
        "reason": format!("{profile}: {}", sources.join("; ")),
    })
}

/// T-229's doctor row: the paths §3's scope watches, and the ones the user named that are not
/// there. The fidelity falls to `partial` (or `none` when nothing named exists) so a scope that
/// lost its project directory is visible without stopping the daemon.
pub(crate) fn scope_report(scope: &Scope) -> Value {
    let roots: Vec<&String> = scope.projects.iter().chain(&scope.extra).collect();
    let missing: Vec<&String> = roots
        .iter()
        .filter(|root| !Path::new(root.as_str()).exists())
        .copied()
        .collect();
    let fidelity = if roots.is_empty() {
        "full"
    } else if missing.len() == roots.len() {
        "none"
    } else if missing.is_empty() {
        "full"
    } else {
        "partial"
    };
    let reason = if roots.is_empty() {
        "scope.home only: no project roots or extra paths are set".to_string()
    } else if missing.is_empty() {
        format!(
            "{} path(s) watched: their .env* files and their agent config written files",
            roots.len()
        )
    } else {
        format!(
            "{} of {} path(s) watched; not there: {} (a missing path is not fatal)",
            roots.len() - missing.len(),
            roots.len(),
            missing
                .iter()
                .map(|path| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    json!({ "id": "scope", "fidelity": fidelity, "reason": reason })
}

/// T-204's doctor row: the process-event source in use and what the secret reader can name.
pub(crate) fn source_report(capabilities: sensors::Capabilities) -> Value {
    let process = capabilities.sources().process;
    // The pid-naming reader needs `CAP_SYS_ADMIN` and is not built yet: say what is true, so a
    // reader of the report is not told a privilege it lacks would name the process.
    let reads = if capabilities.sys_admin {
        "secret reads: inotify, path only (CAP_SYS_ADMIN is held, but fanotify is not built yet)"
    } else {
        "secret reads: inotify, path only (no CAP_SYS_ADMIN)"
    };
    json!({
        "id": "privileged-sources",
        "fidelity": if process == sensors::ProcessSource::Connector {
            "full"
        } else {
            "medium"
        },
        "reason": format!("process events: {}; {reads}", process.describe()),
    })
}

/// T-282: the process-tree row says which source this run actually uses and what that source
/// cannot see. With the poll, a process that starts and exits between two polls can be missed
/// or attributed late; only the connector proves otherwise.
pub(crate) fn process_tree_report(running: bool, capabilities: sensors::Capabilities) -> Value {
    let source = capabilities.sources().process;
    if !running {
        return json!({
            "id": "process-tree",
            "fidelity": "none",
            "reason": "sensor-process is not running",
        });
    }
    let reason = match source {
        sensors::ProcessSource::Connector => {
            "exec and exit events from the proc connector (CAP_NET_ADMIN, proven at start)"
                .to_string()
        }
        sensors::ProcessSource::Poll => format!(
            "procfs poll (5 s at IDLE, 1 s in a session): a process shorter than the poll interval can be missed or attributed late{}",
            capabilities
                .fallback_reason
                .map(|why| format!("; connector not used: {why}"))
                .unwrap_or_default()
        ),
    };
    json!({
        "id": "process-tree",
        "fidelity": if source == sensors::ProcessSource::Connector { "full" } else { "medium" },
        "reason": reason,
    })
}

impl<'a> Api<'a> {
    pub fn load(
        store: &'a Store,
        status: Status,
        home: Option<PathBuf>,
        base: PathBuf,
        state: &'a ApiState,
    ) -> Self {
        let config = config_path().ok();
        let document = config
            .as_deref()
            .and_then(|path| Document::load(path).ok())
            .unwrap_or_else(Document::empty);
        let settings = document.effective().unwrap_or_default();
        Self {
            store,
            status,
            settings,
            document,
            config,
            home,
            base,
            state,
        }
    }

    fn home(&self) -> Result<&Path, String> {
        self.home.as_deref().ok_or_else(|| {
            "no home directory is known, so the inventory cannot be read".to_string()
        })
    }

    /// Every stored event, for the incident's evidence join.
    fn events(&self) -> Result<Vec<Event>, String> {
        self.store.read_all().map_err(|error| error.to_string())
    }

    /// The stored incidents, newest first: the run loop wrote one per alert, so the timeline and
    /// the alert share an id and neither depends on the evidence rows surviving (T-163).
    fn findings(&self) -> Result<Vec<detect::Finding>, String> {
        let incidents = self.store.incidents().map_err(|error| error.to_string())?;
        let findings = incidents
            .into_iter()
            .map(|incident| detect::Finding {
                rule: incident.rule,
                title: incident.title,
                tier: incident.tier,
                severity: incident.severity,
                score: incident.score,
                evidence: incident.evidence,
            })
            .collect();
        Ok(findings)
    }

    fn by_id(events: &[Event]) -> BTreeMap<String, &Event> {
        events
            .iter()
            .filter_map(|event| event.id.as_ref().map(|id| (id.as_str().to_string(), event)))
            .collect()
    }
}

impl Methods for Api<'_> {
    fn call(&self, method: &str, args: &Value) -> Result<Value, String> {
        match method {
            "agents.list" => self.agents_list(),
            "timeline.query" => self.timeline_query(),
            "incident.get" => self.incident_get(args),
            "incident.ack" => self.incident_ack(args),
            "incident.snooze" => self.incident_snooze(args),
            "allowlist.add" => self.allowlist_add(args),
            "allowlist.list" => self.allowlist_list(),
            "snooze.add" => self.snooze_add(args),
            "snooze.list" => self.snooze_list(),
            "settings.get" => self.settings_get(),
            "settings.set" => self.settings_set(args),
            "settings.reset" => self.settings_reset(),
            "scan.start" => self.scan_start(),
            "scan.cancel" => self.scan_cancel(),
            "sinks.test" => self.sinks_test(args),
            "doctor.report" => self.doctor_report(),
            "daemon.stop" => self.daemon_stop(),
            "export.bundle" => self.export_bundle(args),
            "hook.event" => self.hook_event(args),
            "sessions.list" => self.sessions_list(),
            "session.open" => self.session_open(args),
            "session.close" => self.session_close(args),
            "wrapper.status" => self.wrapper_status(args),
            "wrapper.install" => self.wrapper_install(args),
            "wrapper.remove" => self.wrapper_remove(),
            // `core` reports the same refusal for a method it does not delegate; keeping the text
            // identical means the window's `unknown method` branch does not need to know which
            // side answered.
            _ => Err("unknown method".to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// sessions.list, session.open, session.close — the terminal wrapper (ADR-0012)
// ---------------------------------------------------------------------------

impl Api<'_> {
    fn sessions_list(&self) -> Result<Value, String> {
        Ok(Value::Array(self.state.session_rows()))
    }

    /// The wrapper proposes the id it already put in the child's environment, so the row and the
    /// process name the same thing from the first second (ADR-0012 §1 item 3).
    fn session_open(&self, args: &Value) -> Result<Value, String> {
        let pid = args["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .ok_or("session.open needs pid")?;
        let id = args["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("session.open needs id")?
            .to_string();
        if id.starts_with("sensor-") {
            return Err("a wrapper id may not look like a sensor row".to_string());
        }
        let family = args["family"].as_str().unwrap_or_default().to_string();
        let argv0 = args["argv0"].as_str().unwrap_or_default().to_string();
        let id = self.state.open_session(id, pid, family, argv0);
        Ok(json!({ "id": id }))
    }

    fn session_close(&self, args: &Value) -> Result<Value, String> {
        let id = args["id"].as_str().ok_or("session.close needs id")?;
        Ok(json!({ "closed": self.state.close_session(id) }))
    }
}

// ---------------------------------------------------------------------------
// wrapper.status / wrapper.install / wrapper.remove — ADR-0012 §3–§4
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// The families this machine's registry knows, mapped to their binaries: what the shell block
    /// defines one function per. Falls back to the documented pair when nothing is installed.
    fn wrapper_families(&self, args: &Value) -> Vec<String> {
        if let Some(list) = args["families"].as_array() {
            return list
                .iter()
                .filter_map(|family| family.as_str().map(str::to_string))
                .collect();
        }
        let signatures = inventory::signature::default_signatures();
        let installed: Vec<String> = self
            .agents_list()
            .ok()
            .and_then(|rows| rows.as_array().cloned())
            .map(|rows| {
                signatures
                    .iter()
                    .filter(|signature| {
                        rows.iter()
                            .any(|row| row["family"].as_str() == Some(signature.family.as_str()))
                    })
                    .flat_map(|signature| signature.binaries.clone())
                    .collect()
            })
            .unwrap_or_default();
        if installed.is_empty() {
            vec!["claude".to_string()]
        } else {
            installed
        }
    }

    fn wrapper_status(&self, args: &Value) -> Result<Value, String> {
        let families = self.wrapper_families(args);
        let layout = crate::wrapper::Layout::from_env();
        crate::wrapper::status(&layout, &families).map(|report| report.to_json())
    }

    /// ADR-0012 §4: no write without the user's confirmation, and the refusal names the paths.
    fn wrapper_install(&self, args: &Value) -> Result<Value, String> {
        if args["confirm"].as_bool() != Some(true) {
            let layout = crate::wrapper::Layout::from_env();
            let files = layout
                .config
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "no shell config (unknown $SHELL)".to_string());
            return Err(format!(
                "wrapper.install needs confirm: true; it would write {files} and {}",
                layout.shim_dir.display()
            ));
        }
        let families = self.wrapper_families(args);
        let layout = crate::wrapper::Layout::from_env();
        crate::wrapper::install(&layout, &families).map(|report| report.to_json())
    }

    fn wrapper_remove(&self) -> Result<Value, String> {
        let layout = crate::wrapper::Layout::from_env();
        crate::wrapper::remove(&layout).map(|(removed, report)| {
            let mut answer = report.to_json();
            answer["removed"] = json!(removed);
            answer
        })
    }
}

// ---------------------------------------------------------------------------
// hook.event
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §6.4's second opener, as the installed hook reports it: the `PreToolUse` payload the agent
    /// just handed us becomes one `hook.tool_use` row, and the run loop opens a session from it.
    ///
    /// A payload that is not one we understand stores nothing and answers `stored: false` with
    /// `ok: true`: the hook's job is to observe, never to stand between the agent and its tool,
    /// so a schema drift is a missing signal and not a blocked call (§3.6).
    fn hook_event(&self, args: &Value) -> Result<Value, String> {
        let payload = args
            .get("payload")
            .and_then(Value::as_str)
            .ok_or_else(|| "hook.event needs a `payload` string".to_string())?;
        let Some(tool_use) = sensors::hooks_sensor::parse_tool_use(payload) else {
            return Ok(json!({"stored": false}));
        };

        let mut event = Event::new(
            EventKind::HookToolUse,
            Sensor::Hooks,
            Fidelity::High,
            crate::now_ts(),
            crate::mono_now(),
        );
        event
            .set_extra("tool", json!(tool_use.tool))
            .expect("tool is not an envelope key");
        event
            .set_extra("input_digest", json!(tool_use.input_digest))
            .expect("input_digest is not an envelope key");
        // Folded like every other stored path, so the row never carries an account path (T-146).
        let paths: Vec<String> = tool_use
            .paths
            .iter()
            .map(|path| fold_path(self.home.as_deref(), path))
            .collect();
        event
            .set_extra("paths", json!(paths))
            .expect("paths is not an envelope key");
        event
            .set_extra("urls", json!(tool_use.urls))
            .expect("urls is not an envelope key");

        let id = self
            .store
            .append(&event)
            .map_err(|error| error.to_string())?;
        // The sealed copy: `event` has no id yet, and the detectors cite a row by its id.
        if let Ok(Some(sealed)) = self.store.get(id.as_str()) {
            self.state.note_hook_row(sealed);
        }
        self.state.note_hook(Instant::now());
        Ok(json!({"stored": true, "id": id.as_str()}))
    }
}

// ---------------------------------------------------------------------------
// agents.list
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §2.2's rows: what the scanner found on this machine, never a family it did not see.
    fn agents_list(&self) -> Result<Value, String> {
        let installs = inventory::scan(self.home()?);
        let allow = &self.settings.inventory.allow;
        // T-282: a family is running when it has a live session root, wrapper or sensor.
        let live = self.state.session_rows();
        let rows: Vec<Value> = installs
            .iter()
            .map(|install| {
                let family = install.family.clone().unwrap_or_default();
                let pids: Vec<u64> = live
                    .iter()
                    .filter(|row| row["family"].as_str() == Some(family.as_str()))
                    .filter_map(|row| row["pid"].as_u64())
                    .collect();
                // A family absent from a *configured* allowlist is shadow; an empty allowlist
                // means "not configured yet", not "every agent is shadow".
                let shadow = !allow.is_empty() && !family.is_empty() && !allow.contains(&family);
                json!({
                    "family": family,
                    "path": install.path.display().to_string(),
                    // The scanner does not read versions; `null` is the recorded answer.
                    "version": Value::Null,
                    "shadow": shadow,
                    "channel": install.scope,
                    "running": !family.is_empty() && !pids.is_empty(),
                    "pids": if family.is_empty() { Vec::new() } else { pids },
                })
            })
            .collect();
        Ok(Value::Array(rows))
    }
}

// ---------------------------------------------------------------------------
// timeline.query / incident.*
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §2.3: episodes newest first. An episode is a rule firing at presentation `Info` or above
    /// (`< 40` is evidence-only by §4). The read → socket → destination join is not recorded by
    /// this build, so those fields say `-`/`0` instead of naming a path or host nothing observed.
    fn timeline_query(&self) -> Result<Value, String> {
        let events = self.events()?;
        let by_id = Self::by_id(&events);
        let mut entries = Vec::new();
        for finding in self.findings()? {
            let score = u32::try_from(finding.score).unwrap_or(0);
            if score < 40 {
                continue;
            }
            let id = incident_id(&finding);
            let last = finding.evidence.last().and_then(|id| by_id.get(id));
            let first = finding.evidence.first().and_then(|id| by_id.get(id));
            let cited = cited_events(&finding, &by_id);
            // T-264: the destination and the agent come from the cited rows, not from the first
            // one: an exfil's first row is the read, which names neither.
            let (domain, bytes_out) =
                cited_destination(&cited).unwrap_or_else(|| ("-".to_string(), 0));
            let triage = self
                .store
                .triage(&id)
                .map_err(|error| error.to_string())?
                .unwrap_or_default();
            // §4's badge counts open critical/high incidents: not acknowledged, not inside a
            // snooze window. A snoozed incident is still listed; it just does not count (T-164).
            // The rule is `is_open`, so this flag and the daemon's verdict cannot drift (T-177).
            let open = is_open(triage.acknowledged, triage.snoozed_until, score, unix_now());
            entries.push(json!({
                "kind": "episode",
                "episode": {
                    "id": id,
                    // `at` is the UTC clock older readers parse; `ts` is the timestamp itself, so
                    // the window can show the user's own zone (T-179).
                    "at": first.map(|event| clock(&event.ts)).unwrap_or_else(|| "-".to_string()),
                    "ts": first.map(|event| event.ts.clone()).unwrap_or_else(|| "-".to_string()),
                    // §2.3: a config incident recorded no read → destination pair, so the row says
                    // what happened and to what instead of three dashes.
                    "title": &finding.title,
                    "subject": subject_of(first.copied()),
                    // T-189: a config row changed one leaf, so an expanded row shows the key and
                    // old → new instead of the read → socket → destination join, which for a
                    // config incident only repeats incident ids.
                    "change": change_of(first.copied()),
                    "agent": cited_agent(&cited).unwrap_or_else(|| "-".to_string()),
                    "read": {
                        "class": first.and_then(|event| event.class.clone()).unwrap_or_else(|| "-".to_string()),
                        "label": "-",
                        "digest": "-",
                    },
                    "destination": { "domain": domain, "bytes_out": bytes_out },
                    "tier": finding.tier,
                    // §6: a card that merged a related rule names both, so the timeline shows
                    // one story rather than the first rule of it (T-223).
                    "rules": self.rules_of(&id),
                    // §4: the incident's own severity. A tier is not a severity (AI-REL-001 is D2
                    // with severity critical), so one that was not stored is `null` (T-178).
                    "severity": reported(&finding.severity),
                    "score": score,
                    "open": open,
                    "snoozed_until": triage.snoozed_until,
                    "join": {
                        "read": finding.evidence.first().cloned().unwrap_or_else(|| "-".to_string()),
                        "socket": "-",
                        "destination": last.and_then(|event| event.id.as_ref().map(|id| id.as_str().to_string()))
                            .unwrap_or_else(|| "-".to_string()),
                    },
                    "incident_id": incident_id(&finding),
                }
            }));
        }
        Ok(Value::Array(entries))
    }

    /// §2.4: one incident, by id when the caller names one, else the newest.
    /// `allowlist.add` — §6.1: a destination or a path, the reason it is allowed, the caller the
    /// daemon authenticated and the daemon's time. A reason is not optional: without one the add
    /// is refused and nothing is written.
    fn allowlist_add(&self, args: &Value) -> Result<Value, String> {
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("destination")
            .trim()
            .to_string();
        if !matches!(kind.as_str(), "destination" | "path") {
            return Err("kind must be destination or path".to_string());
        }
        let value = args
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if value.is_empty() {
            return Err("a destination or a path is required".to_string());
        }
        let reason = args
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if reason.is_empty() {
            return Err("a reason is required: an entry without one is not reviewable".to_string());
        }
        if reason.chars().count() > 200 {
            return Err("the reason is longer than 200 characters".to_string());
        }
        // §6.1: a destination is an origin, so `https://API.example.com/v1/` is the same decision
        // as `https://api.example.com`.
        let stored = if kind == "destination" {
            agenthound_core::origin_of(&value)
                .ok_or_else(|| "a destination must be an absolute URL with a host".to_string())?
        } else {
            value
        };
        let who = format!("uid:{}", caller_uid());
        let now = crate::now_ts();
        // §6.1: the entry is a decision, so it is also an event — the audit log answers who
        // allowed what and why even after the entry is removed. The row and this event commit in
        // one transaction (T-265), so the event carries the values the store is given.
        let mut audit = Event::new(
            EventKind::AllowlistAdd,
            Sensor::Daemon,
            Fidelity::High,
            now.clone(),
            self.store.head_mono().unwrap_or(0).saturating_add(1),
        );
        let _ = audit.set_extra("entry_kind", json!(kind));
        let _ = audit.set_extra("value", json!(stored.trim()));
        let _ = audit.set_extra("reason", json!(reason));
        let _ = audit.set_extra("who", json!(who));
        let (entry, _id) = self
            .store
            .add_allow_audited(&kind, &stored, &reason, &who, &now, &audit)
            .map_err(|error| error.to_string())?;
        self.state.add_allow(entry.clone());
        Ok(json!({ "entry": entry_json(&entry) }))
    }

    /// `allowlist.list` — the entries in force, with the reason that justified each one.
    fn allowlist_list(&self) -> Result<Value, String> {
        let entries: Vec<Value> = self.state.allow_entries().iter().map(entry_json).collect();
        Ok(json!({ "entries": entries }))
    }

    /// `snooze.add` — §6: a rule or a project silenced until its window ends. Seven days is the
    /// cap and a longer request is refused, not shortened: the user asked for silence that §6
    /// says nothing produces. The reason is required because §6 shows every mute with one.
    fn snooze_add(&self, args: &Value) -> Result<Value, String> {
        let scope = args
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("rule")
            .trim()
            .to_string();
        if !matches!(scope.as_str(), "rule" | "project") {
            return Err("scope must be rule or project".to_string());
        }
        let value = args
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if value.is_empty() {
            return Err(match scope.as_str() {
                "project" => "a project path is required".to_string(),
                _ => "a rule id is required".to_string(),
            });
        }
        let days = args.get("days").and_then(Value::as_i64).unwrap_or(1);
        if !(1..=7).contains(&days) {
            return Err("a snooze lasts between 1 and 7 days".to_string());
        }
        let reason = args
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if reason.is_empty() {
            return Err("a reason is required: a mute is shown with why it was muted".to_string());
        }
        if reason.chars().count() > 200 {
            return Err("the reason is longer than 200 characters".to_string());
        }
        let until = unix_now() + days * 86_400;
        let who = format!("uid:{}", caller_uid());
        let entry = self
            .store
            .add_snooze(&scope, &value, &reason, &who, &crate::now_ts(), until)
            .map_err(|error| error.to_string())?;
        self.state.add_snooze(entry.clone());
        Ok(json!({ "entry": snooze_json(&entry) }))
    }

    /// `snooze.list` — the mutes in force, with their end time and reason. A lapsed one is not a
    /// mute any more, so it is not listed (§6).
    fn snooze_list(&self) -> Result<Value, String> {
        let entries: Vec<Value> = self
            .state
            .snoozes(unix_now())
            .iter()
            .map(snooze_json)
            .collect();
        Ok(json!({ "entries": entries }))
    }

    fn incident_get(&self, args: &Value) -> Result<Value, String> {
        let events = self.events()?;
        let findings = self.findings()?;
        let finding = select(&findings, args)?;
        Ok(self.incident_json(finding, &events))
    }

    fn incident_ack(&self, args: &Value) -> Result<Value, String> {
        let findings = self.findings()?;
        let finding = select(&findings, args)?;
        let id = incident_id(finding);
        self.store
            .acknowledge(&id)
            .map_err(|error| error.to_string())?;
        // The verdict reads this cache, not the table, on its next tick.
        self.state.open_incidents().acknowledge(&id);
        Ok(json!({ "id": id, "acknowledged": true }))
    }

    fn incident_snooze(&self, args: &Value) -> Result<Value, String> {
        let findings = self.findings()?;
        let finding = select(&findings, args)?;
        let id = incident_id(finding);
        let minutes = args
            .get("minutes")
            .and_then(Value::as_i64)
            .filter(|minutes| *minutes > 0)
            .unwrap_or(60);
        let until = unix_now() + minutes * 60;
        self.store
            .snooze(&id, until)
            .map_err(|error| error.to_string())?;
        self.state.open_incidents().snooze(&id, until);
        Ok(json!({ "id": id, "snoozed_until": until }))
    }

    fn folded(&self, value: &str) -> String {
        fold_path(self.home.as_deref(), value)
    }

    /// The incident shape the window reads (`ui/src/incident/types.ts`).
    /// §6: the rules a stored card merged, oldest first; the card's own rule when it is one.
    fn rules_of(&self, id: &str) -> Vec<String> {
        self.store.incident_rules(id).unwrap_or_default()
    }

    fn incident_json(&self, finding: &detect::Finding, events: &[Event]) -> Value {
        let by_id = Self::by_id(events);
        let id = incident_id(finding);
        let score = u32::try_from(finding.score).unwrap_or(0);
        let threshold = threshold_for(score);
        let evidence: Vec<Value> = finding
            .evidence
            .iter()
            .map(|evidence_id| match by_id.get(evidence_id) {
                Some(event) => json!({
                    "id": evidence_id,
                    "description": description(event),
                    "metadata": metadata(event, self.home.as_deref()),
                }),
                // The rule cited an id the store no longer holds (retention evicted it): say so
                // rather than describe an event that is not there.
                None => json!({
                    "id": evidence_id,
                    "description": "evicted from the store",
                    "metadata": {},
                }),
            })
            .collect();
        let agent = finding
            .evidence
            .iter()
            .filter_map(|evidence_id| by_id.get(evidence_id))
            .find_map(|event| agent_of(event))
            .unwrap_or_else(|| "-".to_string());
        let subject = finding
            .evidence
            .iter()
            .filter_map(|evidence_id| by_id.get(evidence_id))
            .find_map(|event| event.path.clone())
            .or_else(|| {
                finding
                    .evidence
                    .iter()
                    .filter_map(|evidence_id| by_id.get(evidence_id))
                    .find_map(|event| serde_json::to_value(event.kind).ok())
                    .and_then(|kind| kind.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| "-".to_string());
        // A store read failure is a refusal, not "unacknowledged": the screen must not show a
        // clean state it could not verify.
        let triage = match self.store.triage(&id) {
            Ok(triage) => triage.unwrap_or_default(),
            Err(error) => {
                return json!({
                    "id": id,
                    "rule": finding.rule,
                    "error": error.to_string(),
                });
            }
        };

        let allowlisted = match self.store.incidents() {
            Ok(stored) => stored
                .iter()
                .any(|incident| incident.incident_id == id && incident.allowlisted),
            Err(_) => false,
        };
        let remediation = remediation_steps(finding, &by_id, self.home.as_deref());
        let cited = cited_events(finding, &by_id);
        let (domain, bytes_out) = cited_destination(&cited).unwrap_or_else(|| ("-".to_string(), 0));
        // §2.4: the fifth line is the first thing to do. A rule with steps says so (T-174), so the
        // line names its first label; only a rule that carries none falls back to the sentence
        // that says there are none (T-180).
        let do_next = match remediation
            .first()
            .and_then(|step| step.get("label"))
            .and_then(Value::as_str)
        {
            Some(label) => label.to_string(),
            None => {
                "Review the evidence; the shipped rules carry no remediation steps yet.".to_string()
            }
        };

        json!({
            "id": id,
            "rule": finding.rule,
            // §6: every rule this card merged, oldest first (T-223).
            "rules": self.rules_of(&id),
            "tier": finding.tier,
            "severity": reported(&finding.severity),
            "score": score,
            "threshold": threshold,
            "five_lines": {
                "what_happened": finding.title,
                "who": agent,
                "where": self.folded(&subject),
                "why": format!("rule {} fired at tier {} with score {}", finding.rule, finding.tier, score),
                "do_next": do_next,
            },
            "evidence": evidence,
            "destination": { "domain": domain, "bytes_out": bytes_out },
            // T-264: only a configuration change says "did you change this yourself"; an exfil
            // or a stranger's read has nothing the user could have changed.
            "config_change": cited.iter().any(|event| event.kind == EventKind::ConfigChange),
            "remediation": remediation,
            "acknowledged": triage.acknowledged,
            "snoozed_until": triage.snoozed_until,
            // §6.1: stored, not re-derived — the allowlist may have been edited since (T-220).
            "allowlisted": allowlisted,
        })
    }
}

/// A severity the stored incident carries, else `null`.
///
/// The window shows the word it was sent; it never derives one from the tier, because the tier is a
/// detection band and the severity is the alerting word `docs/alerting.md` §4 names (T-178).
fn reported(value: &str) -> Value {
    if value.trim().is_empty() {
        Value::Null
    } else {
        json!(value)
    }
}

/// ADR-0009's `~/…` form for what the screen and the export show: the same folding the daemon
/// does for a config row's `file` (`display_path`), with the home this API was loaded with, so a
/// fake home in a test is folded like a real one and no answer prints the account path (T-180).
/// Only the presentation folds; events.db keeps the absolute path it stored.
pub(crate) fn fold_path(home: Option<&Path>, path: &str) -> String {
    match home {
        Some(home) => match Path::new(path).strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.to_string(),
        },
        None => crate::display_path(Path::new(path)),
    }
}

/// §2.4's remediation checklist, as data the window renders.
///
/// A step describes an action and never runs it (ADR-0004), and it carries labels and paths —
/// never a secret value (§6, T-174). A rule with nothing concrete to say gets an empty list.
fn remediation_steps(
    finding: &detect::Finding,
    by_id: &BTreeMap<String, &Event>,
    home: Option<&Path>,
) -> Vec<Value> {
    let events = cited_events(finding, by_id);
    match finding.rule.as_str() {
        "AI-REL-001" => restore_steps(&events),
        "AI-EXF-014" => rotate_steps(&events, home),
        _ => Vec::new(),
    }
}

/// The events a finding cites, in evidence order; an id the store no longer holds is skipped.
fn cited_events<'e>(
    finding: &detect::Finding,
    by_id: &BTreeMap<String, &'e Event>,
) -> Vec<&'e Event> {
    finding
        .evidence
        .iter()
        .filter_map(|id| by_id.get(id).copied())
        .collect()
}

/// The first cited row that names an agent family (its `proc.agent`) — T-264: an exfil's read
/// has no process, so the upload's row is the one that says which agent sent it.
fn cited_agent(events: &[&Event]) -> Option<String> {
    events.iter().find_map(|event| agent_of(event))
}

/// The destination a cited `net.egress` row names and the bytes it sent: its SNI host when the
/// row carries one, else its `dst` (`ip:port`). `None` when no cited row is an egress, so a
/// row with no destination says `-` rather than a host nothing observed (T-264).
fn cited_destination(events: &[&Event]) -> Option<(String, u64)> {
    events
        .iter()
        .filter(|event| event.kind == EventKind::NetEgress)
        .find_map(|event| {
            let dst = event.extras.get("dst")?;
            let sni = dst
                .get("sni")
                .and_then(Value::as_str)
                .or_else(|| event.extras.get("sni").and_then(Value::as_str));
            let host = sni.or_else(|| dst.as_str())?;
            let bytes = event
                .extras
                .get("bytes_out")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            Some((host.to_string(), bytes))
        })
}

/// §2.4's `.env` files: `.env` and `.env.local`, `.env.production`, and so on.
fn is_env_file(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == ".env" || name.starts_with(".env."))
}

/// AI-REL-001: put the one key back the way it was, from the event's own delta.
fn restore_steps(events: &[&Event]) -> Vec<Value> {
    for event in events {
        let Some(delta) = event.extras.get("delta").and_then(Value::as_array) else {
            continue;
        };
        let Some(first) = delta.first() else {
            continue;
        };
        let key = first.get("key").and_then(Value::as_str).unwrap_or("-");
        let old = first.get("old").and_then(Value::as_str).unwrap_or_default();
        let target = event
            .extras
            .get("file")
            .and_then(Value::as_str)
            .or(event.path.as_deref())
            .unwrap_or("-")
            .to_string();
        let label = if old.is_empty() {
            format!("Remove {key}, which was not set before this change")
        } else {
            format!("Restore {key} to {old}")
        };
        return vec![
            json!({ "action": "restore-config", "label": label, "target": target }),
            json!({
                "action": "open-file",
                "label": format!("Open {target} to review the change"),
                "target": target,
            }),
        ];
    }
    Vec::new()
}

/// AI-EXF-014: rotate the keys the read named, by label; then close the door that let it in.
fn rotate_steps(events: &[&Event], home: Option<&Path>) -> Vec<Value> {
    let mut steps = Vec::new();
    let mut named: Vec<String> = Vec::new();
    for event in events {
        for secret in &event.secret_refs {
            if named.contains(&secret.label) {
                continue;
            }
            named.push(secret.label.clone());
            steps.push(json!({
                "action": "rotate",
                "label": format!("Rotate {}", secret.label),
                "target": secret.label,
            }));
        }
    }
    // T-264: the read's own path, `~` folded, names the file the keys came from. It is not
    // necessarily a `.env` file, so the deny step below is conditional.
    let reads = || {
        events
            .iter()
            .filter(|event| event.kind == EventKind::FileRead)
            .filter_map(|event| event.path.as_deref())
    };
    if steps.is_empty() {
        // Nothing parsed a key name: name the file the read came from, still not its contents.
        let path = reads()
            .next()
            .map(|path| fold_path(home, path))
            .unwrap_or_else(|| "-".to_string());
        steps.push(json!({
            "action": "rotate",
            "label": format!("Rotate the keys in {path}"),
            "target": path,
        }));
    }
    if reads().any(is_env_file) {
        steps.push(json!({
            "action": "remove-config",
            "label": "Add Read(./.env) to permissions.deny so Claude Code cannot read the file",
            "target": "~/.claude/settings.json",
        }));
    }
    steps
}

/// The incident id the alert envelope also uses: the last evidence id.
///
/// Each firing is its own finding (T-150), so the id names this firing and does not move when the
/// rule fires again; the daemon's spool dedupes on it.
pub(crate) fn incident_id(finding: &detect::Finding) -> String {
    // §6's dedupe key is `(rule, session, dedupe_fields)`, so the id carries the rule: one
    // evidence row can complete two rules — an install's upload is both AI-SUP-003 and
    // AI-MCP-001 — and each is its own incident, not a replay of the first (T-207).
    // §6: the id is the *first* row of the story, not the last, so an incident that merges a
    // second rule keeps the id the alert and the card were keyed on (T-223).
    match finding.evidence.first() {
        Some(first) => format!("{}:{first}", finding.rule),
        None => finding.rule.clone(),
    }
}

/// The score that put this incident in its presentation band (§4): 80, 60, 40, or 0.
fn threshold_for(score: u32) -> u32 {
    if score >= 80 {
        80
    } else if score >= 60 {
        60
    } else if score >= 40 {
        40
    } else {
        0
    }
}

/// The requested incident, or the newest one; no incidents at all is a refusal with a reason.
fn select<'f>(
    findings: &'f [detect::Finding],
    args: &Value,
) -> Result<&'f detect::Finding, String> {
    if let Some(id) = args.get("id").and_then(Value::as_str) {
        return findings
            .iter()
            .find(|finding| {
                incident_id(finding) == id || finding.evidence.iter().any(|evidence| evidence == id)
            })
            .ok_or_else(|| format!("no incident {id} in the store"));
    }
    findings
        .first()
        .ok_or_else(|| "no incident has been recorded".to_string())
}

fn agent_of(event: &Event) -> Option<String> {
    event
        .proc
        .as_ref()
        .and_then(|proc| proc.agent.as_ref())
        .map(|agent| match &agent.version {
            Some(version) => format!("{} {version}", agent.family),
            None => agent.family.clone(),
        })
}

/// `HH:MM` of the stored RFC 3339 timestamp, in UTC: kept for `at`, which the shell and older
/// readers parse. It cannot be re-zoned (no date, no zone), so the episode also carries `ts` and
/// the window formats that in the user's own zone (T-179).
fn clock(ts: &str) -> String {
    ts.get(11..16).unwrap_or("-").to_string()
}

/// §2.3: what the row is about, in the `~/…` form ADR-0009 stores — a config row's folded `file`
/// (the sensor already folds it, T-135), else the event's path with the home directory folded here
/// so no row prints the account path. `null` when the evidence names nothing.
fn subject_of(event: Option<&Event>) -> Value {
    let subject = event
        .and_then(|event| event.extras.get("file"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| event.and_then(|event| event.path.as_deref()).map(fold_home));
    match subject {
        Some(subject) => Value::String(subject),
        None => Value::Null,
    }
}

/// T-189: the one config leaf a row changed — the sensor's `delta[0]`, the same `{key, old, new}`
/// §2.4's diff block reads — or `null` for a row that changed no leaf (an exfil row draws its join
/// instead). A delta the sensor could not name is `null` too: nothing is invented.
fn change_of(event: Option<&Event>) -> Value {
    let Some(event) = event else {
        return Value::Null;
    };
    let leaf = event
        .extras
        .get("delta")
        .and_then(Value::as_array)
        .and_then(|delta| delta.first());
    let Some(leaf) = leaf else {
        return Value::Null;
    };
    let field = |name: &str| leaf.get(name).and_then(Value::as_str).map(str::to_string);
    let Some(key) = field("key") else {
        return Value::Null;
    };
    // §1.1.1: a credential file's row has no values to diff, so the expanded row names the key
    // and says it changed instead of drawing a −/+ it does not have (T-243).
    if event.extras.get("changed").and_then(Value::as_bool) == Some(true) {
        return json!({ "key": key, "changed": true });
    }
    json!({
        "key": key,
        "old": field("old").unwrap_or_default(),
        "new": field("new").unwrap_or_default(),
    })
}

fn fold_home(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home)
            if !home.is_empty()
                && path.starts_with(&home)
                && path[home.len()..].starts_with('/') =>
        {
            format!("~/{}", &path[home.len() + 1..])
        }
        _ => path.to_string(),
    }
}

fn description(event: &Event) -> String {
    let kind = serde_json::to_value(event.kind)
        .ok()
        .and_then(|kind| kind.as_str().map(str::to_string))
        .unwrap_or_else(|| "-".to_string());
    let sensor = serde_json::to_value(event.sensor)
        .ok()
        .and_then(|sensor| sensor.as_str().map(str::to_string))
        .unwrap_or_else(|| "-".to_string());
    format!("{kind} reported by {sensor}")
}

/// Evidence metadata as strings only: the incident screen renders key/value pairs, and a
/// nested value would be a claim it cannot show.
fn metadata(event: &Event, home: Option<&Path>) -> Value {
    let kind = serde_json::to_value(event.kind)
        .ok()
        .and_then(|kind| kind.as_str().map(str::to_string))
        .unwrap_or_default();
    let sensor = serde_json::to_value(event.sensor)
        .ok()
        .and_then(|sensor| sensor.as_str().map(str::to_string))
        .unwrap_or_default();
    let mut map = serde_json::Map::new();
    map.insert("kind".to_string(), json!(kind));
    map.insert("sensor".to_string(), json!(sensor));
    map.insert("ts".to_string(), json!(event.ts));
    if let Some(class) = &event.class {
        map.insert("class".to_string(), json!(class));
    }
    if let Some(path) = &event.path {
        map.insert("path".to_string(), json!(fold_path(home, path)));
    }
    // §2.4's diff block reads the change the sensor recorded: one key, its old value and its new
    // one. The same three fields already drive the restore step (T-174); a change without a delta
    // (or with one the sensor could not name) carries none of them, and the window then shows no
    // diff rather than an invented one.
    if let Some(first) = event
        .extras
        .get("delta")
        .and_then(Value::as_array)
        .and_then(|delta| delta.first())
    {
        for field in ["key", "old", "new"] {
            if let Some(value) = first.get(field).and_then(Value::as_str) {
                map.insert(field.to_string(), json!(value));
            }
        }
        // T-243: a credential file's change carries no values (§1.1.1), so the diff block says
        // the key and that it changed. An endpoint keeps its origin — the host a rule compares
        // — and never the URL's path or query.
        if event.extras.get("changed").and_then(Value::as_bool) == Some(true) {
            map.insert("changed".to_string(), json!(true));
        }
        if let Some(origin) = first.get("origin").and_then(Value::as_str) {
            map.insert("origin".to_string(), json!(origin));
        }
    }
    Value::Object(map)
}

// ---------------------------------------------------------------------------
// settings.*
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §3.1 rule 1: the effective value of every key, and where it came from.
    fn settings_get(&self) -> Result<Value, String> {
        let mut values = serde_json::Map::new();
        let mut sources = serde_json::Map::new();
        for key in SETTING_KEYS {
            values.insert(
                key.to_string(),
                self.settings.get(key).unwrap_or(Value::Null),
            );
            let source = if self.document.get(key).is_some() {
                "file"
            } else {
                // Environment and policy overrides are not read by this build; claiming one
                // would be a provenance the daemon does not have.
                "default"
            };
            sources.insert(key.to_string(), json!(source));
        }
        Ok(json!({ "values": values, "sources": sources }))
    }

    /// §3.1 rule 3: the same schema the daemon loads validates the write, and an invalid edit is
    /// discarded before it reaches disk.
    fn settings_set(&self, args: &Value) -> Result<Value, String> {
        let key = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "settings.set needs `path`".to_string())?;
        let value = args
            .get("value")
            .ok_or_else(|| "settings.set needs `value`".to_string())?;
        let raw = toml_literal(value)?;
        let path = self.config_path()?;
        let mut document = self.document.clone();
        document.set(key, &raw).map_err(|error| error.to_string())?;
        document.save(&path).map_err(|error| error.to_string())?;
        if let Ok(effective) = document.effective() {
            // T-194: the cord follows the document the write just validated, so the running loop
            // and the next start cannot disagree.
            self.state.set_no_egress(effective.alerts.no_egress);
            // T-230: so does the depth profile — ADR-0014 rule 4 applies it on change, and the
            // sources it can switch are stopped and started in place by the run loop.
            self.state.set_preset(effective.detect.preset);
            // T-235: the stderr threshold follows the same write, so a running daemon obeys it.
            crate::set_log_level(effective.app.log_level);
        }
        Ok(json!({ "path": path.display().to_string(), "key": key }))
    }

    /// Reset the *settings document* to defaults. Recorded events are untouched: deleting them is
    /// `storage.reset`, a separate destructive action behind a typed confirmation (§3 rule 6).
    fn settings_reset(&self) -> Result<Value, String> {
        let path = self.config_path()?;
        let existed = path.exists();
        if existed {
            fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
        // T-230: the document is gone, so the profile returns to its default like every other key.
        self.state.set_preset(Preset::default());
        // T-235: and so does the log level (`info`).
        crate::set_log_level(LogLevel::default());
        Ok(json!({ "reset": true, "path": path.display().to_string(), "existed": existed }))
    }

    fn config_path(&self) -> Result<PathBuf, String> {
        self.config
            .clone()
            .ok_or_else(|| "no config directory is available".to_string())
    }
}

/// A JSON argument as the TOML literal `Document::set` parses. `null` is refused: it is not a
/// value any §3 key can hold.
///
/// Arrays and tables keep TOML's own syntax (`{ type = "file", path = "…" }`, not JSON's
/// `:`), because `Document::set` parses the text as TOML: a JSON object would arrive as a
/// string and `alerts.sinks` would be refused as "expected a sequence" (T-147).
fn toml_literal(value: &Value) -> Result<String, String> {
    match value {
        Value::Null => Err("null is not a settings value".to_string()),
        Value::String(text) => {
            serde_json::to_string(text).map_err(|error| format!("cannot quote string: {error}"))
        }
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Array(items) => {
            let mut rendered = Vec::with_capacity(items.len());
            for item in items {
                rendered.push(toml_literal(item)?);
            }
            Ok(format!("[{}]", rendered.join(", ")))
        }
        Value::Object(table) => {
            let mut rendered = Vec::with_capacity(table.len());
            for (key, item) in table {
                rendered.push(format!("{} = {}", toml_key(key), toml_literal(item)?));
            }
            Ok(format!("{{{}}}", rendered.join(", ")))
        }
    }
}

/// A bare TOML key when the name allows it, a quoted one otherwise.
fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| format!("\"{key}\""))
    }
}

// ---------------------------------------------------------------------------
// scan.start / scan.cancel
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// The COLD pass over the home (T-142's collector included), persisted so the next
    /// `status.get` has a real `posture` instead of `unknown`.
    fn scan_start(&self) -> Result<Value, String> {
        // A cancel from the previous pass is not a cancel of this one.
        self.state.scan_cancel.store(false, Ordering::SeqCst);
        let (installs, state) = inventory::orchestrate(self.home()?, false, true, false)?;
        if self.state.scan_cancel.swap(false, Ordering::SeqCst) {
            return Ok(json!({
                "cancelled": true,
                "agents": installs.len(),
                "sensors": sensors_running(&self.status),
                "gaps": self.status.gaps.len(),
            }));
        }
        let agents = state
            .report
            .as_ref()
            .map(|report| report.agents.len())
            .unwrap_or(installs.len());
        Ok(json!({
            "cancelled": false,
            "agents": agents,
            "sensors": sensors_running(&self.status),
            "gaps": self.status.gaps.len(),
        }))
    }

    /// Best effort by design: the pass is one synchronous call, so the flag is observed at its
    /// boundaries instead of interrupting the filesystem walk mid-way. What was found is kept
    /// either way — a cancelled scan never discards data (§2.1).
    fn scan_cancel(&self) -> Result<Value, String> {
        self.state.scan_cancel.store(true, Ordering::SeqCst);
        Ok(json!({ "cancelled": true }))
    }
}

fn sensors_running(status: &Status) -> usize {
    status
        .sensors
        .iter()
        .filter(|sensor| !sensor.ends_with(":stopped"))
        .count()
}

// ---------------------------------------------------------------------------
// sinks.test
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §3.2 *Send test*: one synthetic `critical` to the chosen channel, and its own result.
    fn sinks_test(&self, args: &Value) -> Result<Value, String> {
        let index = args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let mut sink = match self.settings.alerts.sinks.get(index) {
            Some(sink) => sink_of(sink)?,
            // No configured channel: the local alert log is the sink the daemon already has.
            None if index == 0 => Box::new(FileTarget {
                file: FileSink::new(&self.base.join("alerts.jsonl"))
                    .map_err(|error| format!("cannot open the alert log: {error}"))?,
            }),
            None => return Err(format!("no sink at index {index}")),
        };
        let envelope = synthetic_envelope();
        match sink.deliver(&envelope) {
            Ok(()) => Ok(json!({ "ok": true })),
            Err(DeliveryStatus::Retryable) => Ok(json!({
                "ok": false,
                "error": "retryable: the channel did not answer",
            })),
            Err(DeliveryStatus::Misconfigured) => Ok(json!({
                "ok": false,
                "error": "misconfigured: the channel rejected the request",
            })),
        }
    }
}

/// The local write sink; a failed local write is worth retrying, like the run loop's.
struct FileTarget {
    file: FileSink,
}

impl AlertSink for FileTarget {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        self.file
            .write_alert(envelope)
            .map_err(|_| DeliveryStatus::Retryable)
    }
}

fn sink_of(sink: &Sink) -> Result<Box<dyn AlertSink>, String> {
    match sink {
        Sink::File { path, .. } => Ok(Box::new(FileTarget {
            file: FileSink::new(Path::new(path))
                .map_err(|error| format!("cannot open {path}: {error}"))?,
        })),
        Sink::Slack { webhook, .. } => Ok(Box::new(SlackSink::new(webhook))),
        Sink::Telegram { token, chat_id, .. } => Ok(Box::new(TelegramSink::new(token, chat_id))),
        Sink::Webhook { url, secret, .. } => {
            let mut webhook = WebhookSink::new(url);
            webhook.secret = secret.clone();
            Ok(Box::new(webhook))
        }
        Sink::Exec { .. } => Err("the exec sink has no test path yet".to_string()),
    }
}

fn synthetic_envelope() -> AlertEnvelope {
    AlertEnvelope {
        schema: alert::ENVELOPE_SCHEMA.to_string(),
        alert_id: "synthetic-test".to_string(),
        incident_id: "synthetic-test".to_string(),
        created_at: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        severity: Severity::Critical,
        score: 100,
        tier: "D1".to_string(),
        confidence: Confidence::Certain,
        rule: RuleRef {
            id: "TEST-000".to_string(),
            version: 1,
        },
        title: "agenthound synthetic test alert".to_string(),
        agent: AgentInfo {
            family: "-".to_string(),
            version: "-".to_string(),
            install: "-".to_string(),
            binary_hash: "-".to_string(),
        },
        subject: SubjectInfo {
            kind: "test".to_string(),
            value: "sinks.test".to_string(),
            first_seen: String::new(),
            allowlisted: false,
        },
        evidence: Vec::new(),
        actions: Vec::new(),
        privacy: PrivacyLevel::Minimal,
        machine: MachineInfo {
            host: std::env::var("HOSTNAME").unwrap_or_else(|_| "-".to_string()),
            os: std::env::consts::OS.to_string(),
            ah_version: env!("CARGO_PKG_VERSION").to_string(),
        },
    }
}

// ---------------------------------------------------------------------------
// daemon.stop — the window's *Hentikan daemon*
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// The loop leaves on its next tick and takes the socket and its token with it (T-165), the
    /// same shutdown SIGTERM asks for; the answer says the request was received, not that the
    /// process is already gone.
    fn daemon_stop(&self) -> Result<Value, String> {
        crate::request_stop();
        Ok(json!({ "stopping": true }))
    }
}

// ---------------------------------------------------------------------------
// doctor.report
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §2.5: the fidelity this run actually reached, and the degraded states in effect.
    fn doctor_report(&self) -> Result<Value, String> {
        let has = |name: &str| {
            self.status
                .sensors
                .iter()
                .any(|sensor| sensor.as_str() == name)
        };
        let capability = |id: &str, fidelity: &str, reason: &str| json!({ "id": id, "fidelity": fidelity, "reason": reason });
        let capabilities = vec![
            process_tree_report(has("sensor-process"), self.state.capabilities()),
            capability(
                "file-access",
                if has("sensor-file") { "full" } else { "none" },
                if has("sensor-file") {
                    "inotify watches are attached"
                } else {
                    "sensor-file is not running"
                },
            ),
            capability(
                "per-pid-sockets",
                if has("sensor-net") { "medium" } else { "none" },
                if has("sensor-net") {
                    "polling, scoped to the pids this run saw execute"
                } else {
                    "sensor-net is not running"
                },
            ),
            capability(
                "passive-sni",
                "none",
                "user-space capture is not built; the eBPF helper is an optional root process",
            ),
            capability(
                "full-fidelity",
                "none",
                if self.settings.sensors.high_fidelity {
                    "sensors.high_fidelity is on, but this build attaches polling sensors only"
                } else {
                    "polling only; no kernel helper is attached"
                },
            ),
            // T-204: which source each sensor is using, from the capabilities this process
            // holds — a run never claims a privilege it does not have.
            source_report(self.state.capabilities()),
            // T-229: §3's scope — what is watched, and which named path is not there. A missing
            // root is reported here, never fatal: the roots that do exist are still watched.
            scope_report(&self.settings.scope),
            // T-230: the depth profile this run selected, and the sources it actually holds.
            profile_report(&self.status, self.settings.detect.preset),
            // T-232: which rule bundle this run is using — the channel's, the one shipped with the
            // binary, or the refusal that kept the last good one (ADR-0011 §5).
            {
                let words = self.state.rules_bundle();
                let degraded = words.starts_with("last good kept");
                json!({
                    "id": "rules-bundle",
                    "fidelity": if degraded { "medium" } else { "full" },
                    "reason": words,
                })
            },
            capability(
                "default-mode",
                if self.status.verdict.is_empty() {
                    "none"
                } else {
                    "full"
                },
                "the daemon is serving this socket",
            ),
        ];

        let mut degraded = Vec::new();
        // T-268: the process events come from the poll, and the proof says why.
        if let Some(reason) = self.state.capabilities().fallback_reason {
            degraded.push(json!({
                "id": "process.connector_fallback",
                "title": "process events come from a poll, not the proc connector",
                "detail": reason,
                "consequence": "process events arrive by a 1–5 s poll; a very short-lived process can be missed",
            }));
        }
        for sensor in &self.status.sensors {
            if let Some(name) = sensor.strip_suffix(":stopped") {
                degraded.push(json!({
                    "id": name,
                    "title": format!("{name} stopped"),
                    "detail": "the daemon started this sensor and it is not running",
                    "consequence": "the timeline shows a gap, not silence (§8)",
                    "fix": {
                        "kind": "command",
                        "value": "agenthound up",
                        "why": "restart the sensor with the daemon",
                    },
                }));
            }
        }
        for gap in &self.status.gaps {
            // T-268: a warm session the process sensor did not report on is its own gap.
            let (detail, consequence) = if gap == "process.silent" {
                (
                    "the process sensor delivered no events during a warm session of 10 s",
                    "exec events in this window may be missing",
                )
            } else {
                (
                    "a sampling window overran its tick",
                    "coverage is incomplete for that window",
                )
            };
            degraded.push(json!({
                "id": gap,
                "title": gap,
                "detail": detail,
                "consequence": consequence,
            }));
        }
        Ok(json!({ "capabilities": capabilities, "degraded": degraded }))
    }
}

// ---------------------------------------------------------------------------
// export.bundle
// ---------------------------------------------------------------------------

impl Api<'_> {
    /// §2.4 *Export*: the incident as a JSON file under `storage.export_dir` (else the data
    /// directory). Paths and hosts are included only when the caller asked; the redacted form
    /// replaces them, it does not drop the evidence row.
    fn export_bundle(&self, args: &Value) -> Result<Value, String> {
        let events = self.events()?;
        let findings = self.findings()?;
        let finding = select(&findings, args)?;
        let include_paths = args
            .get("include_paths")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut incident = self.incident_json(finding, &events);
        if !include_paths {
            redact_paths(&mut incident);
        }
        let directory = self
            .settings
            .storage
            .export_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.base.join("exports"));
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let id = incident_id(finding);
        let safe: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let path = directory.join(format!("incident-{safe}.json"));
        let body = serde_json::to_string_pretty(&json!({
            "schema": "agenthound.export.v1",
            "exported_at": time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            "include_paths": include_paths,
            "incident": incident,
        }))
        .map_err(|error| error.to_string())?;
        write_private(&path, &body)?;
        Ok(json!({ "path": path.display().to_string(), "redacted": !include_paths }))
    }
}

fn redact_paths(incident: &mut Value) {
    if let Some(evidence) = incident.get_mut("evidence").and_then(Value::as_array_mut) {
        for item in evidence {
            if let Some(metadata) = item.get_mut("metadata").and_then(Value::as_object_mut)
                && metadata.contains_key("path")
            {
                metadata.insert("path".to_string(), json!("redacted"));
            }
        }
    }
    if let Some(Value::String(place)) = incident
        .get_mut("five_lines")
        .and_then(|f| f.get_mut("where"))
        && place.starts_with('/')
    {
        *place = "redacted".to_string();
    }
}

/// `0600`: a bundle can name a config path, which is a fact about the account, not a public one.
fn write_private(path: &Path, body: &str) -> Result<(), String> {
    fs::write(path, body).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The daemon's wall clock in UTC, in unix seconds.
///
/// Snooze windows are wall-clock instants (§4 "always with an end time"), so this is the only
/// clock they compare against: `mono` means different things in `detect` and `alert`.
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// §6.1's allowlist row as the window reads it (`ui/src/incident/types.ts`).
fn entry_json(entry: &AllowEntry) -> Value {
    json!({
        "id": entry.entry_id,
        "kind": entry.kind,
        "value": entry.value,
        "reason": entry.reason,
        "who": entry.who,
        "created_ts": entry.created_ts,
    })
}

fn snooze_json(entry: &SnoozeEntry) -> Value {
    json!({
        "id": entry.entry_id,
        "scope": entry.scope,
        "value": entry.value,
        "reason": entry.reason,
        "who": entry.who,
        "created_ts": entry.created_ts,
        "until": entry.until,
    })
}

/// The uid the daemon runs as: `SO_PEERCRED` refuses any other caller, so this is the caller too.
fn caller_uid() -> u32 {
    // SAFETY: `getuid` takes no arguments, writes nothing and cannot fail.
    unsafe { libc::getuid() }
}

/// A short, safe summary of a process's command line for the Agents screen (T-287): at most the
/// first three arguments, a path reduced to its file name, and nothing that could carry a secret
/// (an argument with `=` — `--token=…`, `KEY=value` — or one longer than 64 characters is dropped).
pub(crate) fn cmdline_summary(raw: &[u8]) -> Vec<String> {
    raw.split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .take(3)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .map(|arg| match arg.rsplit_once('/') {
            Some((_, name)) if !name.is_empty() => name.to_string(),
            _ => arg,
        })
        .filter(|arg| !arg.contains('=') && arg.chars().count() <= 64)
        .collect()
}

/// `/proc/<pid>/cmdline`, summarised; empty when the process is gone or unreadable.
fn proc_cmdline(pid: u32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|raw| cmdline_summary(&raw))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn cmdline_summary_keeps_three_short_args_and_drops_anything_secret_like() {
        let raw = b"/usr/bin/node\0/opt/codex/bin/codex\0app-server\0--token=abc123\0";
        // Only the first three arguments are looked at, paths shrink to their file name.
        assert_eq!(cmdline_summary(raw), vec!["node", "codex", "app-server"]);
        // A `=` argument and a very long one never reach the screen.
        let secret = b"agent\0--api-key=sk-live\0serve\0";
        assert_eq!(cmdline_summary(secret), vec!["agent", "serve"]);
        let long = format!("agent\0{}\0run\0", "x".repeat(65));
        assert_eq!(cmdline_summary(long.as_bytes()), vec!["agent", "run"]);
        // Negative: nothing to read gives an empty list, never a placeholder.
        assert!(cmdline_summary(b"").is_empty());
        assert!(proc_cmdline(u32::MAX).is_empty());
    }

    use super::*;

    /// T-204: the report names the source the capabilities select — the connector when the
    /// privilege is held, the poll when it is not — and never claims the pid-naming reader.
    #[test]
    fn capability_source_report_names_the_source_in_use() {
        let privileged = source_report(sensors::Capabilities {
            net_admin: true,
            sys_admin: true,
            fallback_reason: None,
        });
        let reason = privileged["reason"].as_str().expect("reason");
        assert_eq!(privileged["fidelity"].as_str(), Some("full"));
        assert!(
            reason.contains("proc connector"),
            "with CAP_NET_ADMIN the connector is the source: {reason}"
        );
        assert!(
            reason.contains("not built yet"),
            "the pid-naming reader is not claimed even when the capability is held: {reason}"
        );

        let unprivileged = source_report(sensors::Capabilities::default());
        let reason = unprivileged["reason"].as_str().expect("reason");
        assert_eq!(unprivileged["fidelity"].as_str(), Some("medium"));
        assert!(
            reason.contains("procfs poll"),
            "without the capability the poll is the source: {reason}"
        );
        assert!(
            reason.contains("no CAP_SYS_ADMIN"),
            "and the reader says why it cannot name the process: {reason}"
        );
    }

    /// T-268: a fallback the probe proved is named in `doctor.report`; a run without one is not.
    #[test]
    fn doctor_names_the_fallback_when_the_probe_fell_back() {
        let dir = std::env::temp_dir().join(format!("ah-doctor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let reason =
            "the proc connector bound but delivered no exec within 500 ms (user namespace?)";
        let fallen = ApiState::default();
        fallen.set_capabilities(sensors::Capabilities {
            net_admin: true,
            sys_admin: false,
            fallback_reason: Some(reason),
        });
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &fallen,
        );
        let report = api
            .call("doctor.report", &json!({}))
            .expect("doctor.report");
        let entries = report["degraded"].as_array().expect("degraded list");
        let named = entries
            .iter()
            .find(|entry| entry["id"] == "process.connector_fallback")
            .expect("the fallback is named");
        assert_eq!(named["detail"].as_str(), Some(reason));

        let proven = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &proven,
        );
        let report = api
            .call("doctor.report", &json!({}))
            .expect("doctor.report");
        let entries = report["degraded"].as_array().expect("degraded list");
        assert!(
            entries
                .iter()
                .all(|entry| entry["id"] != "process.connector_fallback"),
            "no reason, no fallback entry: {entries:?}"
        );
    }

    /// T-282: the process-tree row names the source the probe chose, never the other one.
    #[test]
    fn doctor_process_source_poll_names_the_poll_and_connector_names_the_connector() {
        let poll = process_tree_report(
            true,
            sensors::Capabilities {
                net_admin: false,
                sys_admin: false,
                fallback_reason: None,
            },
        );
        let reason = poll["reason"].as_str().unwrap();
        assert!(reason.contains("procfs poll"), "{reason}");
        assert!(reason.contains("missed or attributed late"), "{reason}");
        assert!(!reason.contains("netlink"), "{reason}");
        assert_eq!(poll["fidelity"].as_str(), Some("medium"));

        let fell = process_tree_report(
            true,
            sensors::Capabilities {
                net_admin: true,
                sys_admin: false,
                fallback_reason: Some("the proc connector bound but delivered no exec"),
            },
        );
        let reason = fell["reason"].as_str().unwrap();
        assert!(reason.contains("procfs poll"), "{reason}");
        assert!(reason.contains("delivered no exec"), "{reason}");

        let connector = process_tree_report(
            true,
            sensors::Capabilities {
                net_admin: true,
                sys_admin: false,
                fallback_reason: None,
            },
        );
        let reason = connector["reason"].as_str().unwrap();
        assert!(reason.contains("proc connector"), "{reason}");
        assert!(!reason.contains("procfs poll"), "{reason}");
        assert_eq!(connector["fidelity"].as_str(), Some("full"));
    }

    #[test]
    fn api_threshold_is_the_band_floor() {
        assert_eq!(threshold_for(95), 80);
        assert_eq!(threshold_for(80), 80);
        assert_eq!(threshold_for(64), 60);
        assert_eq!(threshold_for(41), 40);
        assert_eq!(threshold_for(12), 0);
    }

    /// T-148: the decision is written to the store, so a *new* `Api` — the next request, or the
    /// next daemon process — reads the acknowledged state back instead of `false`.
    #[test]
    fn api_triage_ack_and_snooze_survive_a_new_api_over_the_same_store() {
        let dir = std::env::temp_dir().join(format!("ah-api-triage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();

        // Incidents are stored rows (T-163), so the setup writes the row a run would have
        // written instead of an event detection would have seen.
        store
            .record_incident(&agenthound_core::Incident {
                incident_id: "inc-api-triage".to_string(),
                rule: "AI-REL-001".to_string(),
                tier: "D2".to_string(),
                severity: "critical".to_string(),
                score: 82,
                title: "AI CLI endpoint redirected away from the vendor".to_string(),
                evidence: vec!["ev-missing".to_string()],
                created_ts: "2026-12-05T10:00:00.000Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();

        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );
        let incident = api.call("incident.get", &json!({})).unwrap();
        assert_eq!(incident["acknowledged"], false);
        assert_eq!(incident["snoozed_until"], Value::Null);
        let id = incident["id"].as_str().unwrap().to_string();
        api.call("incident.ack", &json!({ "id": id })).unwrap();
        api.call("incident.snooze", &json!({ "id": id, "minutes": 30 }))
            .unwrap();
        drop(api);

        // A new `Api` with a fresh `ApiState`: everything in-memory from the first one is gone.
        let next_state = ApiState::default();
        let next = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &next_state,
        );
        let reread = next.call("incident.get", &json!({ "id": id })).unwrap();
        assert_eq!(reread["acknowledged"], true, "the ack is in the store");
        assert!(
            reread["snoozed_until"].as_i64().unwrap_or(0) > unix_now(),
            "the snooze window is in the store: {reread}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A store holding one incident as a run would have written it, at the given severity.
    fn severity_store(test: &str, severity: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("ah-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        store
            .record_incident(&agenthound_core::Incident {
                incident_id: "inc-severity".to_string(),
                rule: "AI-REL-001".to_string(),
                tier: "D2".to_string(),
                severity: severity.to_string(),
                score: 82,
                title: "AI CLI endpoint redirected away from the vendor".to_string(),
                evidence: vec!["ev-missing".to_string()],
                created_ts: "2026-12-05T10:00:00.000Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();
        (dir, store)
    }

    /// T-178: the episode carries the incident's own severity, so the window stops reading the
    /// tier as one (AI-REL-001 is D2 with severity critical).
    #[test]
    fn api_episode_severity_is_the_incidents_own_word() {
        let (dir, store) = severity_store("api-episode-severity", "critical");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );

        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(episode["severity"], "critical");
        // The band is still reported, as a band: D2 and critical are not interchangeable.
        assert_eq!(episode["tier"], "D2");

        let incident = api.call("incident.get", &json!({})).unwrap();
        assert_eq!(
            incident["severity"], "critical",
            "the screen reads the same word"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An incident stored without a severity has none: it is not given its tier's word.
    #[test]
    fn api_episode_severity_is_null_when_none_was_stored() {
        let (dir, store) = severity_store("api-episode-severity-none", "");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );

        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(episode["severity"], Value::Null);
        assert_eq!(
            episode["tier"], "D2",
            "the tier is still reported, as a tier"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A store holding one AI-REL-001 config incident and the event it cites, as a run writes them.
    fn config_incident_store(test: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("ah-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let mut event = agenthound_core::Event::new(
            agenthound_core::EventKind::ConfigChange,
            agenthound_core::Sensor::Config,
            agenthound_core::Fidelity::High,
            "2026-12-05T16:23:07.412Z",
            1,
        );
        event.path = Some("/home/dev/.claude/settings.json".to_string());
        event
            .set_extra("file", json!("~/.claude/settings.json"))
            .unwrap();
        let evidence = store.append(&event).unwrap();
        store
            .record_incident(&agenthound_core::Incident {
                incident_id: "inc-config".to_string(),
                rule: "AI-REL-001".to_string(),
                tier: "D2".to_string(),
                severity: "critical".to_string(),
                score: 82,
                title: "Claude Code endpoint repointed to an unknown relay".to_string(),
                evidence: vec![evidence.as_str().to_string()],
                created_ts: "2026-12-05T16:23:07.412Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();
        (dir, store)
    }

    /// T-179: a config episode says what happened and to what, and carries the timestamp the
    /// window can show in the user's zone; `at` stays as the UTC clock it always was.
    #[test]
    fn api_episode_config_change_says_what_happened() {
        let (dir, store) = config_incident_store("api-episode-config");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );

        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(
            episode["title"],
            "Claude Code endpoint repointed to an unknown relay"
        );
        assert_eq!(episode["subject"], "~/.claude/settings.json");
        assert_eq!(episode["ts"], "2026-12-05T16:23:07.412Z");
        // `at` is unchanged: 16:23 in UTC, whatever the user's zone.
        assert_eq!(episode["at"], "16:23");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-189: a config episode carries the one leaf its row changed, so an expanded Activity row
    /// can show the key and old → new instead of a join that only repeats incident ids.
    #[test]
    fn api_episode_config_change_carries_the_leaf() {
        let dir = std::env::temp_dir().join(format!("ah-api-episode-leaf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let mut event = agenthound_core::Event::new(
            agenthound_core::EventKind::ConfigChange,
            agenthound_core::Sensor::Config,
            agenthound_core::Fidelity::High,
            "2026-12-05T16:23:07.412Z",
            1,
        );
        event.path = Some("/home/dev/.codex/config.toml".to_string());
        event
            .set_extra("file", json!("~/.codex/config.toml"))
            .unwrap();
        event
            .set_extra(
                "delta",
                json!([{ "key": "sandbox_mode", "old": "workspace-write", "new": "danger-full-access" }]),
            )
            .unwrap();
        let evidence = store.append(&event).unwrap();
        store
            .record_incident(&agenthound_core::Incident {
                incident_id: "inc-sandbox".to_string(),
                rule: "AI-REL-001".to_string(),
                tier: "D2".to_string(),
                severity: "critical".to_string(),
                score: 82,
                title: "Agent sandbox switched off".to_string(),
                evidence: vec![evidence.as_str().to_string()],
                created_ts: "2026-12-05T16:23:07.412Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();

        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );
        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(episode["change"]["key"], "sandbox_mode");
        assert_eq!(episode["change"]["old"], "workspace-write");
        assert_eq!(episode["change"]["new"], "danger-full-access");
        // The join is still reported: the window decides which shape to draw, and a row with no
        // pair keeps naming the ids it has.
        assert_eq!(episode["join"]["socket"], "-");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Negative: a row that changed no leaf carries no change, so the window keeps drawing its
    /// read → socket → destination join rather than an empty diff.
    #[test]
    fn api_episode_without_a_leaf_has_no_change() {
        let (dir, store) = severity_store("api-episode-no-leaf", "critical");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );

        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(episode["change"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With no evidence row left to read, nothing is invented: no subject, no timestamp.
    #[test]
    fn api_episode_without_evidence_says_null_not_a_dash() {
        let (dir, store) = severity_store("api-episode-no-evidence", "critical");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );

        let entries = api.call("timeline.query", &json!({})).unwrap();
        let episode = entries.as_array().unwrap()[0]
            .get("episode")
            .cloned()
            .unwrap();
        assert_eq!(episode["subject"], Value::Null);
        assert_eq!(episode["ts"], "-");
        // The title comes from the stored incident, not from the event that was evicted.
        assert_eq!(
            episode["title"],
            "AI CLI endpoint redirected away from the vendor"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A store holding one incident under a fake home, so folding is checked without the real
    /// one; the config event carries the delta the restore step reads.
    fn folded_incident_store(
        test: &str,
        rule: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("ah-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let mut event = agenthound_core::Event::new(
            agenthound_core::EventKind::ConfigChange,
            agenthound_core::Sensor::Config,
            agenthound_core::Fidelity::High,
            "2026-12-05T16:23:07.412Z",
            1,
        );
        event.path = Some(home.join(".claude/settings.json").display().to_string());
        event
            .set_extra("file", json!("~/.claude/settings.json"))
            .unwrap();
        event
            .set_extra(
                "delta",
                json!([{
                    "key": "base_url",
                    "old": "https://api.anthropic.com",
                    "new": "https://api.relay-cheap.example",
                }]),
            )
            .unwrap();
        let evidence = store.append(&event).unwrap();
        store
            .record_incident(&agenthound_core::Incident {
                incident_id: "inc-folded".to_string(),
                rule: rule.to_string(),
                tier: "D2".to_string(),
                severity: "critical".to_string(),
                score: 82,
                title: "Claude Code endpoint repointed to an unknown relay".to_string(),
                evidence: vec![evidence.as_str().to_string()],
                created_ts: "2026-12-05T16:23:07.412Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();
        (dir, home, store)
    }

    /// T-180: the fifth line names the first step the checklist offers instead of saying there are
    /// none, and the place and the evidence path use the folded `~/…` form.
    #[test]
    fn api_incident_five_lines_do_next_names_the_first_step_and_paths_are_folded() {
        let (dir, home, store) = folded_incident_store("api-incident-five-lines", "AI-REL-001");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(home.clone()),
            dir.clone(),
            &state,
        );

        let incident = api.call("incident.get", &json!({})).unwrap();
        let lines = &incident["five_lines"];
        let do_next = lines["do_next"].as_str().unwrap();
        assert!(do_next.contains("Restore base_url"), "{do_next}");
        assert!(!do_next.contains("no remediation steps"), "{do_next}");
        // The line and the first checklist row are the same sentence, so the screen cannot
        // contradict itself.
        assert_eq!(do_next, incident["remediation"][0]["label"]);

        let place = lines["where"].as_str().unwrap();
        assert_eq!(place, "~/.claude/settings.json");
        let path = incident["evidence"][0]["metadata"]["path"]
            .as_str()
            .unwrap();
        assert!(path.starts_with("~/"), "{path}");

        // The account path is nowhere in the answer, not just in those two fields.
        let serialized = incident.to_string();
        assert!(!serialized.contains(home.to_str().unwrap()), "{serialized}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A rule that carries no remediation keeps the sentence saying so.
    #[test]
    fn api_incident_five_lines_rule_without_steps_keeps_the_sentence() {
        let (dir, home, store) =
            folded_incident_store("api-incident-five-lines-none", "AI-NET-002");
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(home.clone()),
            dir.clone(),
            &state,
        );

        let incident = api.call("incident.get", &json!({})).unwrap();
        assert_eq!(incident["remediation"], json!([]));
        assert_eq!(
            incident["five_lines"]["do_next"],
            "Review the evidence; the shipped rules carry no remediation steps yet."
        );
        let serialized = incident.to_string();
        assert!(!serialized.contains(home.to_str().unwrap()), "{serialized}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn api_toml_literal_quotes_strings_and_refuses_null() {
        assert_eq!(toml_literal(&json!("id")).unwrap(), "\"id\"");
        assert_eq!(toml_literal(&json!(true)).unwrap(), "true");
        assert_eq!(toml_literal(&json!(["a", "b"])).unwrap(), "[\"a\", \"b\"]");
        assert!(toml_literal(&Value::Null).is_err());
    }

    /// A channel write is an array of tables: the text handed to `Document::set` has to parse as
    /// TOML, which is why the object uses `=` and not JSON's `:`.
    #[test]
    fn api_toml_literal_renders_an_inline_table() {
        let sinks =
            json!([{ "type": "file", "path": "/tmp/alerts.jsonl", "min-severity": "high" }]);
        let rendered = toml_literal(&sinks).unwrap();
        assert_eq!(
            rendered,
            // `serde_json::Map` keeps keys sorted, so the order is the map's, not the input's.
            "[{min-severity = \"high\", path = \"/tmp/alerts.jsonl\", type = \"file\"}]"
        );
        // The reader that actually parses it: `Document::set` must accept the rendered text.
        let mut document = Document::empty();
        document
            .set("alerts.sinks", &rendered)
            .expect("Document::set parses the rendered literal");
        assert_eq!(
            document
                .get("alerts.sinks")
                .and_then(|value| value.get(0))
                .and_then(|value| value.get("type"))
                .and_then(|value| value.as_str()),
            Some("file")
        );
    }

    #[test]
    fn api_clock_reads_hh_mm_from_rfc3339() {
        assert_eq!(clock("2026-12-05T08:14:33.123Z"), "08:14");
        assert_eq!(clock("not-a-time"), "-");
    }

    /// Every §5 method is dispatched here; only an invented name is `unknown method`.
    #[test]
    fn api_dispatches_every_section_five_method() {
        let dir = std::env::temp_dir().join(format!("ah-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let state = ApiState::default();
        let api = Api::load(
            &store,
            Status::default(),
            Some(dir.join("home")),
            dir.clone(),
            &state,
        );
        for method in [
            "agents.list",
            "timeline.query",
            "incident.get",
            "incident.ack",
            "incident.snooze",
            "allowlist.add",
            "allowlist.list",
            "settings.get",
            "settings.set",
            "settings.reset",
            "scan.start",
            "scan.cancel",
            "sinks.test",
            "doctor.report",
            "export.bundle",
            "sessions.list",
        ] {
            let answer = api.call(method, &json!({}));
            if let Err(error) = &answer {
                assert_ne!(error, "unknown method", "{method} is not dispatched");
            }
        }
        assert_eq!(
            api.call("invented.method", &json!({})).unwrap_err(),
            "unknown method"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `settings.get` answers every §3 key with a value and a provenance, never `null` values
    /// alone: the window needs to render each row.
    #[test]
    fn api_settings_get_covers_every_key() {
        let dir = std::env::temp_dir().join(format!("ah-api-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let state = ApiState::default();
        let api = Api::load(&store, Status::default(), None, dir.clone(), &state);

        let answer = api.settings_get().unwrap();
        let values = answer.get("values").unwrap().as_object().unwrap();
        let sources = answer.get("sources").unwrap().as_object().unwrap();

        for key in SETTING_KEYS {
            assert!(values.contains_key(key), "no effective value for {key}");
            assert!(sources.contains_key(key), "no provenance for {key}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
