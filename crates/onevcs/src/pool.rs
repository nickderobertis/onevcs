//! The pool: warm worktree slots an identity keeps between sessions.
//!
//! A slot is structurally a run root that survives `session close`. It lives under
//! `<identity dir>/pool/<n>/` with its own `--shared --no-checkout` clone — never
//! several slots on one clone, for the per-clone lock reason `workspace.rs`'s header
//! gives — its worktree, and a `slot.json` naming the lender it borrows from. A session
//! placed on one works in it exactly as it works in a run root: the occupancy lease,
//! the process census, the dirty-tree preservation, the hand-back and the stray-work
//! refusal all address the slot directory as the run root, and the record names it.
//!
//! What differs is the two ends. Taking a slot swaps the branch **in place** in the
//! existing worktree, so an incremental build sees a branch diff rather than an empty
//! tree; returning one detaches the worktree onto the base, resets it, and cleans the
//! untracked files without touching the ignored ones — `.gitignore` being the
//! repository's own declaration of what is build output — so the next session finds
//! `target/`, `node_modules/` and `.venv/` still there.
//!
//! **A slot is idle iff no session record in state `open` names it and its maintenance
//! claim is void** — null, or naming a process that is no longer running. That is the
//! same record-based proof [`crate::workspace`]'s reclamation uses for run roots, and
//! deliberately not a second liveness test: an open record whose owner exited holds its
//! slot until `session close` or `onevcs sweep` forgets it, because a session opened
//! from the command line has no owner process from the instant its token is printed.
//!
//! Sizing is the host's, per identity, in `$ONEVCS_HOME/workspaces.yml`
//! ([`crate::workspaces`]): each host can afford a different amount of concurrent disk.
//! The pool is lazy — a slot is cut when a session needs one and fewer than `pool`
//! exist — so an identity that only ever has one concurrent task only ever has one
//! slot. Past the pool, sessions overflow into disposable run roots under `runs/`
//! exactly as before, up to `overflow`, and are then refused with
//! [`Error::PoolExhausted`] rather than made to wait.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{self, Error, Result};
use crate::session::{Lifecycle, SessionRequest, SessionToken};
use crate::store::{self, Resolution};
use crate::workspace::{self, ProcessStart, Record, Ref};
use crate::workspaces::{self, Bound, Overrides, Resolved};
use crate::{git, guidance, ids, lock, processes};

mod maintain;

pub use maintain::{
    pool_maintain, IdentityMaintenance, IdentityOutcome, MaintainReport, SlotDisk, SlotMaintenance,
    SlotOutcome,
};

/// The version of the slot record this build writes and reads.
pub const SLOT_VERSION: u32 = 1;

/// A stored instant, checked where it is read.
///
/// The check is in the conversion, so a slot record carrying a `created`, a
/// `last_maintained` or a claim's `since` that is not a timestamp this build can order
/// by does not deserialize at all — it is a broken slot rather than a status line
/// carrying whatever was in the file. The shape is the one [`ids::timestamp`] writes,
/// which is what every other stored instant in this crate is held to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Timestamp(String);

impl TryFrom<String> for Timestamp {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        match ids::is_timestamp(&value) {
            true => Ok(Timestamp(value)),
            false => Err(format!(
                "{value:?} is not a timestamp this build can order by (RFC3339, millisecond, \
                 UTC)"
            )),
        }
    }
}

impl From<Timestamp> for String {
    fn from(stamp: Timestamp) -> Self {
        stamp.0
    }
}

impl Timestamp {
    /// Now, as [`ids::timestamp`] writes it.
    fn now() -> Self {
        Timestamp(ids::timestamp())
    }
}

/// What one slot records about itself, in `slot.json`.
///
/// The fields a maintenance verb fills — `maintaining`, `last_maintained` and
/// `last_outcome` — are declared and read here and first written by that verb, so a
/// consumer reading `pool status` against them meets one shape from the day slots exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SlotRecord {
    /// The schema version this record was written at.
    pub version: u32,
    /// The slot's number, which is its directory's name.
    pub number: u32,
    /// The identity key the slot belongs to.
    pub identity: String,
    /// The execution checkout the slot's clone borrows from — its lender. A slot is
    /// bound to it: a session cloning from another checkout never takes this slot.
    pub execution_checkout: PathBuf,
    /// When the slot was cut.
    pub created: Timestamp,
    /// The claim the maintenance verb holds while it runs in the slot, or `null`.
    pub maintaining: Option<Claim>,
    /// When maintenance last finished, or `null` where none has run.
    pub last_maintained: Option<Timestamp>,
    /// How the last maintenance ended, or `null` where none has run.
    pub last_outcome: Option<MaintenanceOutcome>,
}

/// The claim a maintenance run writes onto the slot it is working in.
///
/// Its owner *is* the process running the command, so a claim whose process is gone is
/// void — cleared by the next reader rather than honoured — and the slot is idle again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Claim {
    /// The process running the maintenance command.
    pub pid: u32,
    /// Its creation identity, so a later process wearing the same pid is not it.
    pub started: ProcessStart,
    /// When the claim was written.
    pub since: Timestamp,
}

impl Claim {
    /// Whether the process that wrote this claim is that same process, still running.
    fn is_live(&self) -> bool {
        workspace::process_started(self.pid) == Some(self.started)
    }
}

/// How a maintenance run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MaintenanceOutcome {
    /// The command exited zero inside its bound.
    Succeeded,
    /// The command exited non-zero, or was ended by a signal, inside its bound.
    Failed {
        /// The exit status, or `None` where a signal ended it.
        exit: Option<i32>,
    },
    /// The bound elapsed first and the command was stopped.
    TimedOut,
}

/// Where one slot is in its life, as `pool status` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum SlotState {
    /// No open session names it and no live maintenance claims it: the next session
    /// may take it.
    Idle,
    /// An open session record names it as its run root.
    InUse {
        /// The session working in it.
        session: SessionToken,
    },
    /// A maintenance run whose process is still running claims it.
    Maintaining {
        /// The process running the maintenance command.
        pid: u32,
        /// When it claimed the slot, RFC3339 — checked where the record was read, and
        /// spelled here as the amendment declares it.
        // llmlint: ignore[invalid_states_unrepresentable] the approved amendment fixes
        // this field as `String`, the way `Acknowledgement::recorded_at` is fixed; the
        // value came through `Timestamp`'s conversion at the read boundary, so nothing
        // that is not a timestamp reaches here.
        since: String,
    },
    /// Its clone or worktree is missing or not a repository, or its record is
    /// unreadable. The next session that would take it recreates it in place.
    Broken {
        /// What is wrong with it.
        reason: String,
    },
}

/// One slot, as `pool status` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotStatus {
    /// The slot's number.
    pub number: u32,
    /// The slot directory: the run root of every session placed on it.
    pub path: PathBuf,
    /// The execution checkout the slot is bound to. Empty where its record could not
    /// be read.
    pub execution_checkout: PathBuf,
    /// Where it is in its life.
    pub state: SlotState,
    /// When maintenance last finished, RFC3339 — checked where the record was read,
    /// and spelled here as the amendment declares it.
    // llmlint: ignore[invalid_states_unrepresentable] the approved amendment fixes this
    // field as `Option<String>`, the way `Acknowledgement::recorded_at` is fixed; the
    // value came through `Timestamp`'s conversion at the read boundary.
    pub last_maintained: Option<String>,
    /// How the last maintenance ended.
    pub last_outcome: Option<MaintenanceOutcome>,
}

/// Why one slot nobody is in is not counted as idle for a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Ineligibility {
    /// It is bound to another execution checkout, and a request lending from this one
    /// never takes it.
    OtherLender {
        /// The checkout it is bound to.
        execution_checkout: PathBuf,
    },
    /// Its last session closed without returning it and live processes are still
    /// working inside it, so an open passes it over.
    HeldByProcess {
        /// Those processes.
        pids: Vec<u32>,
    },
    /// It is broken, and bound to this request's checkout: the session that takes it
    /// recreates it in place, so `admits` and `admitted` still count it.
    Broken {
        /// What is wrong with it.
        detail: String,
    },
    /// It is broken and neither its record nor its clone names a lender: any request
    /// takes it and recreates it in place, so `admits` and `admitted` still count it.
    NoLender {
        /// What is wrong with it.
        detail: String,
    },
}

/// One slot a capacity does not count as idle for its request, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IneligibleSlot {
    /// The slot's number.
    pub number: u32,
    /// Why it is not counted.
    pub reason: Ineligibility,
}

/// How many sessions one identity can admit right now for one request, and whether
/// that request would be placed.
///
/// Advisory: it reads the same records `open` reads, applies the request's overrides
/// over the same layering, and judges each slot by the same lender and occupancy test
/// a placement takes it on — and `open` is what decides. `admitted` is true for a
/// request whose pinned branch an open session already holds, because that open
/// resumes in place and places nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCapacity {
    /// The identity key.
    pub identity: String,
    /// The pool size the request resolves to.
    pub pool: u32,
    /// How many slots exist, whatever their state.
    pub slots: u32,
    /// How many of them are idle *for this request*: bound to its execution checkout,
    /// and with nothing still working inside them. `slots` is exactly this, `in_use`,
    /// `maintaining` and the length of `ineligible`.
    pub idle: u32,
    /// How many an open session names.
    pub in_use: u32,
    /// How many a live maintenance run claims.
    pub maintaining: u32,
    /// The overflow bound the request resolves to.
    pub overflow: Bound,
    /// How many sessions of the identity are open under `runs/`, which is what the
    /// overflow bound counts.
    pub overflow_in_use: u32,
    /// How many more opens the identity admits now, across its slots and its overflow.
    pub admits: Bound,
    /// Whether *this* request would be placed now.
    pub admitted: bool,
    /// Every slot nobody is in that `idle` does not count, by number, each with why.
    /// Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ineligible: Vec<IneligibleSlot>,
    /// The open session holding the slot the request's
    /// [`worktree_of`](SessionRequest::worktree_of) names, which this request waits
    /// for: set only then, with `admitted` false and `admits` nought, because that
    /// open places nothing until the holder closes. Omitted when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<SessionToken>,
}

/// What `pool status` reports: the capacity, and every slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolStatus {
    /// The resolved maintenance and the layer supplying it.
    pub maintenance: crate::repository_config::MaintenanceSource,
    /// The identity's capacity, resolved with no per-open override.
    pub capacity: WorkspaceCapacity,
    /// Every slot, by number.
    pub slots: Vec<SlotStatus>,
}

/// What `pool prune` did: which slots it removed, and which it kept and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    /// The slots removed, by number.
    pub removed: Vec<u32>,
    /// The slots kept, each with the reason.
    pub kept: Vec<(u32, String)>,
}

/// The pool directory of one identity.
pub(crate) fn pool_dir(identity_root: &Path) -> PathBuf {
    identity_root.join("pool")
}

/// The lock identity that serializes placement over one identity's pool.
///
/// Held from the survey to the record's save, so two opens cannot both take one idle
/// slot or both count the same overflow headroom. Short by construction — a shared
/// clone and a checkout — and never held across the fetch, which happens before it.
pub(crate) fn placement_identity(pool: &Path) -> String {
    format!("pool:{}", pool.display())
}

/// Yield checkout turns while queueing for placement: the current placer keeps
/// this lock through its record save and may need a checkout read to finish.
/// Reacquire the caller's turn before it surveys or changes any slot.
pub(crate) fn placement_turn(pool: &Path) -> Result<lock::Guard> {
    crate::checkout_reads::mutating(|| lock::exclusive(&placement_identity(pool)))
}

/// Where one slot's record is written.
fn record_path(slot: &Path) -> PathBuf {
    slot.join("slot.json")
}

/// What a run root's slot record says of maintenance, for a read deciding whether its
/// worktree is at rest.
#[cfg(unix)]
pub(crate) enum Maintenance {
    /// The run root is no slot.
    NoSlot,
    /// A maintenance run claims the slot.
    Claimed,
    /// The record is there and this build cannot read it: no proof the slot is idle.
    Unreadable,
    /// Unclaimed, with what its last maintenance recorded, serialized.
    Idle(String),
}

#[cfg(unix)]
pub(crate) fn maintenance_of(run_root: &Path) -> Maintenance {
    let raw = match std::fs::read_to_string(record_path(run_root)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Maintenance::NoSlot,
        Err(_) => return Maintenance::Unreadable,
    };
    let Ok(record) = serde_json::from_str::<SlotRecord>(&raw) else {
        return Maintenance::Unreadable;
    };
    if record.version != SLOT_VERSION {
        return Maintenance::Unreadable;
    }
    if record.maintaining.is_some() {
        return Maintenance::Claimed;
    }
    match serde_json::to_string(&(&record.last_maintained, &record.last_outcome)) {
        Ok(last) => Maintenance::Idle(last),
        Err(_) => Maintenance::Unreadable,
    }
}

/// Read one slot's record, or say why it cannot be acted on.
///
/// Serde proves the shape and nothing else, and every field here is handed to git or
/// to the filesystem afterwards — so a record that disagrees with the directory it
/// was read from is refused here, the way a session record naming a different token
/// than its file is: one declaring another version, numbered for another slot,
/// belonging to another identity, or lending from a path that is not absolute is a
/// broken slot rather than one to place a session on.
fn read_record(
    slot: &Path,
    number: u32,
    identity: &str,
) -> std::result::Result<SlotRecord, String> {
    let path = record_path(slot);
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("its record at {} cannot be read: {e}", path.display()))?;
    let record: SlotRecord = serde_json::from_str(&raw)
        .map_err(|e| format!("its record at {} is malformed: {e}", path.display()))?;
    if record.version != SLOT_VERSION {
        return Err(format!(
            "its record at {} declares version {}; this build reads version {SLOT_VERSION}",
            path.display(),
            record.version
        ));
    }
    if record.number != number {
        return Err(format!(
            "its record at {} is for slot {}, not for slot {number}",
            path.display(),
            record.number
        ));
    }
    if record.identity != identity {
        return Err(format!(
            "its record at {} belongs to {:?}, not to {identity:?}",
            path.display(),
            record.identity
        ));
    }
    if !record.execution_checkout.is_absolute() {
        return Err(format!(
            "its record at {} names an execution checkout at {}, which is not an absolute path",
            path.display(),
            record.execution_checkout.display()
        ));
    }
    Ok(record)
}

/// Write one slot's record whole.
fn write_record(slot: &Path, record: &SlotRecord) -> Result<()> {
    let path = record_path(slot);
    let json = serde_json::to_string_pretty(record).map_err(error::at("serialize", &path))?;
    crate::home::atomic_write(&path, &format!("{json}\n"))
}

/// One slot as the survey found it.
#[derive(Debug, Clone)]
struct Surveyed {
    number: u32,
    dir: PathBuf,
    /// Its record, where it read.
    record: Option<SlotRecord>,
    state: SlotState,
}

impl Surveyed {
    fn clone_dir(&self) -> PathBuf {
        self.dir.join("clone")
    }

    fn worktree(&self) -> PathBuf {
        self.dir.join("worktree")
    }

    fn lender(&self) -> Option<&Path> {
        self.record
            .as_ref()
            .map(|record| record.execution_checkout.as_path())
    }

    fn takeable(&self) -> bool {
        matches!(self.state, SlotState::Idle | SlotState::Broken { .. })
    }

    fn status(&self) -> SlotStatus {
        SlotStatus {
            number: self.number,
            path: self.dir.clone(),
            execution_checkout: self.lender().map(Path::to_path_buf).unwrap_or_default(),
            state: self.state.clone(),
            last_maintained: self
                .record
                .as_ref()
                .and_then(|record| record.last_maintained.clone())
                .map(String::from),
            last_outcome: self.record.as_ref().and_then(|record| record.last_outcome),
        }
    }
}

/// Everything one placement or one report reads about an identity's pool, read once.
struct Survey {
    pool: PathBuf,
    slots: Vec<Surveyed>,
    /// Every open record of the identity, whichever kind of root it names.
    open: Vec<Record>,
}

impl Survey {
    /// The open sessions of the identity placed under `runs/`, which is what the
    /// overflow bound counts. A stale open record counts until it is closed or
    /// forgotten, and the refusal names it with its liveness so an operator can tell.
    fn overflow(&self) -> Vec<&Record> {
        self.open
            .iter()
            .filter(|record| record.slot.is_none())
            .collect()
    }

    fn count(&self, wanted: impl Fn(&SlotState) -> bool) -> u32 {
        u32::try_from(self.slots.iter().filter(|slot| wanted(&slot.state)).count())
            .unwrap_or(u32::MAX)
    }
}

/// Read every slot of an identity, and decide the state of each.
///
/// A claim whose process is gone is void and is cleared here, by the reader, so a
/// maintenance run that died leaves nothing a later reader has to reason about.
fn survey(identity: &str, pool: &Path) -> Result<Survey> {
    let open: Vec<Record> = workspace::all()?
        .into_iter()
        .filter(|record| record.identity == identity && record.state == Lifecycle::Open)
        .collect();
    let mut slots = Vec::new();
    // A pool nothing has cut a slot under yet is empty; one that is there and cannot
    // be read is refused naming it, because every answer below — idle, in use, how
    // many exist — would otherwise be answered from a listing nobody got.
    let entries = match std::fs::read_dir(pool) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Survey {
                pool: pool.to_path_buf(),
                slots,
                open,
            })
        }
        Err(e) => return Err(error::at("read the pool at", pool)(e)),
    };
    for entry in entries {
        // llmlint: ignore[changed_behavior_has_e2e] uncovered: a listing that yields
        // an entry it cannot even name. No interface this crate exposes can produce
        // one — the entries here are directories this crate created — so a journey for
        // it would be a fixture standing in for the kernel's `readdir`; it is refused
        // rather than skipped for the reason the directory itself is.
        let entry = entry.map_err(error::at("read the pool at", pool))?;
        let dir = entry.path();
        // Anything that is not a numbered directory is not a slot: a stray file an
        // operator dropped here is neither counted nor removed.
        let Some(number) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
            .filter(|number| *number > 0)
        else {
            continue;
        };
        if !dir.is_dir() {
            continue;
        }
        let (record, state) = state_of(&dir, number, identity, &open);
        slots.push(Surveyed {
            number,
            dir,
            record,
            state,
        });
    }
    slots.sort_by_key(|slot| slot.number);
    Ok(Survey {
        pool: pool.to_path_buf(),
        slots,
        open,
    })
}

/// The state of one slot: broken, in use, maintaining, or idle — in that order, because
/// each answer is decided by something the next would have to trust.
fn state_of(
    dir: &Path,
    number: u32,
    identity: &str,
    open: &[Record],
) -> (Option<SlotRecord>, SlotState) {
    let record = match read_record(dir, number, identity) {
        Ok(record) => record,
        Err(reason) => return (None, SlotState::Broken { reason }),
    };
    let clone = dir.join("clone");
    let worktree = dir.join("worktree");
    if matches!(crate::checkout_reads::available(&clone), Ok(false)) {
        if let Some(holder) = open.iter().find(|held| held.run_root == dir) {
            return (
                Some(record),
                SlotState::InUse {
                    session: SessionToken(holder.token.to_string()),
                },
            );
        }
    }
    if !git::is_repo(&clone) {
        return (
            Some(record),
            SlotState::Broken {
                reason: format!(
                    "its clone at {} is missing or not a repository",
                    clone.display()
                ),
            },
        );
    }
    if !git::is_repo(&worktree) {
        return (
            Some(record),
            SlotState::Broken {
                reason: format!(
                    "its worktree at {} is missing or not a repository",
                    worktree.display()
                ),
            },
        );
    }
    if let Some(holder) = open.iter().find(|held| held.run_root == dir) {
        return (
            Some(record),
            SlotState::InUse {
                session: SessionToken(holder.token.to_string()),
            },
        );
    }
    if let Some(claim) = record.maintaining.clone() {
        if claim.is_live() {
            return (
                Some(record),
                SlotState::Maintaining {
                    pid: claim.pid,
                    since: claim.since.into(),
                },
            );
        }
        // Void: the process that wrote it is gone. Cleared best-effort, because the
        // answer is the same whether or not the write lands.
        let mut cleared = record.clone();
        cleared.maintaining = None;
        let _ = write_record(dir, &cleared);
        return (Some(cleared), SlotState::Idle);
    }
    (Some(record), SlotState::Idle)
}

/// The local branches of a slot's clone that its lender does not reach: the ones a
/// hand-back could not copy, which is the only way a branch outlives a return there.
///
/// A clone that is not there holds nothing, which is the one negative answer that is
/// a fact rather than a failure. One that is there and cannot be listed is `Err`,
/// carrying git's refusal: a count nobody got is not a count of none, and what this
/// decides is whether a slot may be removed.
pub(crate) fn retained_branches(
    clone: &Path,
    lender: Option<&Path>,
) -> std::result::Result<Vec<String>, String> {
    if !git::is_repo(clone) {
        return Ok(Vec::new());
    }
    let branches = git::branches(clone).map_err(|e| e.to_string())?;
    Ok(branches
        .into_iter()
        .filter(|branch| {
            let reached = match (git::tip(clone, &format!("refs/heads/{branch}")), lender) {
                (Some(tip), Some(lender)) => git::refs_reach(lender, &tip),
                _ => false,
            };
            !reached
        })
        .collect())
}

/// Why an idle slot is kept rather than removed, or `None` where it may go.
///
/// `judge` is the checkout a slot with no readable lender is judged against — the
/// requester's execution checkout at a placement, the publication checkout at a prune
/// — so a slot whose record is gone can still be shown to retain nothing, rather than
/// standing broken for ever because nothing could say.
fn keeps(slot: &Surveyed, judge: &Path) -> Option<String> {
    match &slot.state {
        SlotState::InUse { session } => {
            return Some(format!("session {} is working in it", session.0));
        }
        SlotState::Maintaining { pid, since } => {
            return Some(format!(
                "a maintenance run (pid {pid}) has claimed it since {since}"
            ));
        }
        SlotState::Idle | SlotState::Broken { .. } => {}
    }
    // llmlint: ignore[changed_behavior_has_e2e] uncovered: git declining to list the
    // branches of a repository this crate has just read as one. No interface this
    // crate exposes produces that, and what it would prove is that the slot is
    // *kept*, which is the answer every other unknown here resolves to.
    let lender = slot.lender().unwrap_or(judge);
    let retained = match retained_branches(&slot.clone_dir(), Some(lender)) {
        Ok(retained) => retained,
        Err(reason) => {
            return Some(format!(
                "its clone could not be asked what it retains, and a count nobody got is not \
                 a count of none: {reason}"
            ))
        }
    };
    if retained.is_empty() {
        return None;
    }
    let names: Vec<&str> = retained.iter().map(String::as_str).collect();
    Some(format!(
        "its clone retains {} — {} its lender {} would not take, and removing the slot is \
         what would make {} unreachable",
        guidance::listed(&names),
        match retained.len() {
            1 => "a branch",
            _ => "branches",
        },
        lender.display(),
        match retained.len() {
            1 => "it",
            _ => "them",
        },
    ))
}

/// Remove one slot that is proven idle, under the exclusive take that proves nobody is
/// inside it right now.
fn remove(slot: &Surveyed) -> std::result::Result<(), String> {
    let _closing = crate::checkout_reads::try_closing(&slot.clone_dir())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "a read is working in it right now".to_owned())?;
    let Some(_exclusive) = lock::try_exclusive(&workspace::occupancy_identity(&slot.dir))
        .map_err(|e| e.to_string())?
    else {
        return Err("a command is working in it right now".to_owned());
    };
    std::fs::remove_dir_all(&slot.dir).map_err(|e| format!("it could not be removed: {e}"))
}

/// Shed every idle slot above the file's pool size, highest number first, keeping any
/// that retains a branch.
///
/// Against the **file's** pool and never a per-process override: `--pool` on one open
/// and `ONEVCS_POOL` in a dispatch's environment place that one session, and a
/// per-process value that removed slots would take the warm pool down every time a
/// node was handed one.
fn shed(survey: &mut Survey, file_pool: u32, judge: &Path) {
    let mut removed = Vec::new();
    for slot in sheddable(survey, file_pool, judge) {
        if remove(slot).is_ok() {
            removed.push(slot.number);
        }
    }
    survey.slots.retain(|slot| !removed.contains(&slot.number));
}

/// The slots a shed against `file_pool` removes, in the order it removes them:
/// takeable ones above the pool size, highest number first, passing over any that is
/// kept for what it retains.
///
/// One answer for the shed itself and for the capacity that predicts it, so the
/// advisory read cannot count a slot as gone that the shed keeps.
fn sheddable<'a>(survey: &'a Survey, file_pool: u32, judge: &Path) -> Vec<&'a Surveyed> {
    let mut surplus = u32::try_from(survey.slots.len())
        .unwrap_or(u32::MAX)
        .saturating_sub(file_pool);
    let mut shed = Vec::new();
    for slot in survey.slots.iter().rev() {
        if surplus == 0 {
            break;
        }
        if !slot.takeable() || keeps(slot, judge).is_some() {
            continue;
        }
        shed.push(slot);
        surplus -= 1;
    }
    shed
}

/// Where a session was placed.
#[derive(Debug)]
pub(crate) enum Placement {
    /// On a slot, whose directory is the session's run root.
    Slot {
        /// Its number.
        number: u32,
        /// Its directory.
        dir: PathBuf,
        /// How much of it the session found already there.
        cut: Cut,
        /// The exclusive take that keeps every other placement, prune and shed off it
        /// until the session's record names it. Dropped by the caller after the save.
        _held: lock::Guard,
        /// The serialization over the whole pool, dropped with the take above.
        _serial: lock::Guard,
    },
    /// Under `runs/`, exactly as every session was placed before there were slots.
    RunRoot {
        /// The serialization over the whole pool, held through the record's save so
        /// two overflow opens cannot both count the same headroom. `None` where the
        /// identity is not pooled and nothing was counted.
        _serial: Option<lock::Guard>,
    },
}

/// Everything a placement decision needs to know about the request.
pub(crate) struct Ask<'a> {
    pub resolution: &'a Resolution,
    pub execution: &'a Path,
    pub resolved: &'a Resolved,
    pub pinned: Option<&'a Ref>,
    pub identity_root: &'a Path,
}

/// Decide where a session goes, in the manager's ruled order and never waiting.
///
/// Surplus idle slots are shed first; then an idle slot bound to this lender — the one
/// the pinned branch's most recent closed session used, where there is one; then a new
/// slot at the lowest free number while fewer than `pool` exist; then a run root under
/// `runs/` while the identity's overflow admits one; then a refusal naming every holder.
/// A `--pool 0` skips the slots and spends the overflow, because the cap is about disk
/// and a session that opted out of reuse still spends it.
pub(crate) fn place(ask: &Ask<'_>) -> Result<Placement> {
    let _reads = crate::checkout_reads::teardown(&ask.resolution.key)?;
    let pool = pool_dir(ask.identity_root);
    crate::home::ensure_dir(&pool)?;
    let serial = placement_turn(&pool)?;
    let mut survey = survey(&ask.resolution.key, &pool)?;
    shed(&mut survey, ask.resolved.file_pool, ask.execution);
    let wanted = ask.resolved.pool.value;
    if wanted > 0 {
        let taken = match take_idle(&survey, ask)? {
            Some(taken) => Some(taken),
            None => match recreate_broken(&survey, ask)? {
                Some(recreated) => Some(recreated),
                None if u32::try_from(survey.slots.len()).unwrap_or(u32::MAX) < wanted => {
                    Some(cut_new(&survey, ask)?)
                }
                None => None,
            },
        };
        if let Some(taken) = taken {
            return Ok(Placement::Slot {
                number: taken.number,
                dir: taken.dir.clone(),
                cut: taken.cut,
                _held: taken.held,
                _serial: serial,
            });
        }
    }
    let overflow_in_use = u32::try_from(survey.overflow().len()).unwrap_or(u32::MAX);
    if ask.resolved.overflow.value.admits(overflow_in_use) {
        return Ok(Placement::RunRoot {
            _serial: Some(serial),
        });
    }
    Err(exhausted(ask, &survey))
}

/// How much of a slot a placement found already there, which is how much `open` has
/// still to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cut {
    /// Nothing: the clone and the worktree are cut from the lender.
    Fresh,
    /// The clone, with every ref it retains; only the worktree is cut, from that
    /// clone — a broken slot whose clone is still a repository.
    KeptClone,
    /// Both, standing as the last return left them: the branch is swapped in place.
    Warm,
}

impl Cut {
    /// Whether the session's opening event reports the slot as cut for it rather
    /// than taken warm: a worktree built from nothing is, whatever the clone kept.
    pub(crate) fn created(self) -> bool {
        self != Cut::Warm
    }
}

/// A slot taken for a placement: its number, its directory, how much of it was
/// there, and the exclusive take.
struct Taken {
    number: u32,
    dir: PathBuf,
    cut: Cut,
    held: lock::Guard,
}

/// The idle slot of this lender the session takes, preferring the pinned branch's own.
fn take_idle(survey: &Survey, ask: &Ask<'_>) -> Result<Option<Taken>> {
    let preferred = match ask.pinned {
        Some(branch) => last_slot_of(&ask.resolution.key, branch)?,
        None => None,
    };
    let mut candidates: Vec<&Surveyed> = survey
        .slots
        .iter()
        .filter(|slot| slot.state == SlotState::Idle && slot.lender() == Some(ask.execution))
        .collect();
    candidates.sort_by_key(|slot| (Some(slot.number) != preferred, slot.number));
    for slot in candidates {
        // The exclusive take is what closes the window between the survey and the
        // record: a prune or another placement that has it is inside this slot now.
        let Some(held) = lock::try_exclusive(&workspace::occupancy_identity(&slot.dir))? else {
            continue;
        };
        if !occupants(slot).is_empty() {
            continue;
        }
        return Ok(Some(Taken {
            number: slot.number,
            dir: slot.dir.clone(),
            cut: Cut::Warm,
            held,
        }));
    }
    Ok(None)
}

/// A broken slot of this lender — or of no readable lender — recreated in place,
/// keeping whatever of it is still usable.
///
/// Only what is broken is rebuilt, because a slot's clone is where a branch the
/// hand-back could not copy lives. A clone that is still a repository is kept with
/// every ref it retains: an unreadable record is rewritten beside it, and a worktree
/// that is missing or not a repository is cut again from that clone. Only a clone that
/// is itself unusable — missing, or not a repository git can read — is removed, and
/// there is nothing it could be asked to retain.
fn recreate_broken(survey: &Survey, ask: &Ask<'_>) -> Result<Option<Taken>> {
    for slot in &survey.slots {
        if !matches!(slot.state, SlotState::Broken { .. }) {
            continue;
        }
        if let Some(taken) = recreate(slot, ask)? {
            return Ok(Some(taken));
        }
    }
    Ok(None)
}

/// One broken slot recreated in place for `ask`, or `None` where another lender's or
/// another holder's it is.
fn recreate(slot: &Surveyed, ask: &Ask<'_>) -> Result<Option<Taken>> {
    // A probe until something is removed: most of a broken slot is kept.
    let Some(_closing) = crate::checkout_reads::try_probing(&slot.clone_dir())? else {
        return Ok(None);
    };
    let clone = slot.clone_dir();
    let worktree = slot.worktree();
    // A slot bound to another lender is not this request's to rebuild any more
    // than to take.
    if bound_lender(slot).is_some_and(|lender| lender != ask.execution) {
        return Ok(None);
    }
    let Some(held) = lock::try_exclusive(&workspace::occupancy_identity(&slot.dir))? else {
        return Ok(None);
    };
    let cut = if git::is_repo(&clone) {
        if git::is_repo(&worktree) {
            Cut::Warm
        } else {
            if worktree.exists() {
                let _removing = crate::checkout_reads::try_closing(&clone)?;
                std::fs::remove_dir_all(&worktree)
                    .map_err(error::at("remove the broken worktree at", &worktree))?;
            }
            // The clone still registers the worktree it lost; a fresh `worktree
            // add` at the same path is refused until that registration is gone.
            git::worktree_prune(&clone)?;
            Cut::KeptClone
        }
    } else {
        let _removing = crate::checkout_reads::try_closing(&clone)?;
        std::fs::remove_dir_all(&slot.dir)
            .map_err(error::at("remove the broken slot at", &slot.dir))?;
        std::fs::create_dir(&slot.dir).map_err(error::at("create", &slot.dir))?;
        Cut::Fresh
    };
    write_record(&slot.dir, &fresh_record(slot.number, ask))?;
    Ok(Some(Taken {
        number: slot.number,
        dir: slot.dir.clone(),
        cut,
        held,
    }))
}

/// The directory of the earlier session a request's
/// [`worktree_of`](SessionRequest::worktree_of) names, as far as the session records
/// alone decide it — or why it cannot be reused.
#[derive(Debug, Clone)]
pub(crate) enum Earlier {
    /// It worked in this slot of the identity's pool.
    Slot { number: u32 },
    /// It worked in this run root under the identity's `runs/`.
    RunRoot { dir: PathBuf },
    /// Its directory is not this request's to reuse.
    Declined { reason: String },
}

/// Which directory the closed session `token` of this identity worked in, read from its
/// record: every way that record does not name one this request may reuse is
/// [`Earlier::Declined`], with the reason, and never a refusal of the open.
pub(crate) fn earlier(
    resolution: &Resolution,
    identity_root: &Path,
    token: &SessionToken,
) -> Earlier {
    let declined = |reason: String| Earlier::Declined { reason };
    let record = match workspace::existing(&token.0) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return declined(format!(
                "no session {:?} is recorded on this host, so there is no directory of its to \
                 reuse",
                token.0
            ))
        }
        Err(failure) => {
            return declined(format!(
                "the record of session {:?} could not be read: {failure}",
                token.0
            ))
        }
    };
    if record.identity != resolution.key {
        return declined(format!(
            "session {:?} is a session of {}, not of {}, and a directory is reused only \
             within one identity",
            token.0, record.identity, resolution.key
        ));
    }
    if record.state == Lifecycle::Open {
        return declined(format!(
            "session {:?} is still open in {}; its directory is reused only once it is \
             closed",
            token.0,
            record.worktree.display()
        ));
    }
    match record.slot {
        Some(number) if record.run_root == pool_dir(identity_root).join(number.to_string()) => {
            Earlier::Slot { number }
        }
        None if record.run_root.parent() == Some(identity_root.join("runs").as_path()) => {
            Earlier::RunRoot {
                dir: record.run_root,
            }
        }
        // llmlint: ignore[changed_behavior_has_e2e] uncovered: every open writes its record's run root as exactly one of the two shapes matched above, so only a record edited by hand — or one a later build lays out differently — names anywhere else; it is declined rather than trusted, because reusing a path this build did not cut is how an open would come to work in somebody else's directory.
        _ => declined(format!(
            "session {:?} worked in {}, which is neither a slot of {}'s pool nor a run root \
             under its runs/",
            token.0,
            record.run_root.display(),
            resolution.key
        )),
    }
}

/// Place a session on slot `number` — the slot the earlier session its request names
/// worked in — or say why it cannot be.
///
/// The slot is taken exactly as [`place`] takes one: warm where it is idle, recreated
/// in place where it is broken, and cut again at the same path where it is gone and
/// the pool still admits a slot of that number. A slot an open session or a live
/// maintenance run holds is waited for rather than declined: refused as
/// [`Error::PoolExhausted`], naming that holder, as [`place`] refuses an identity with
/// nothing left — so a caller that holds on that answer holds on this one too.
pub(crate) fn place_on(
    ask: &Ask<'_>,
    number: u32,
    earlier: &SessionToken,
) -> Result<std::result::Result<Placement, String>> {
    let _reads = crate::checkout_reads::teardown(&ask.resolution.key)?;
    let pool = pool_dir(ask.identity_root);
    crate::home::ensure_dir(&pool)?;
    let serial = placement_turn(&pool)?;
    let mut survey = survey(&ask.resolution.key, &pool)?;
    shed(&mut survey, ask.resolved.file_pool, ask.execution);
    let pool_size = &ask.resolved.pool;
    if pool_size.value == 0 {
        return Ok(Err(format!(
            "this open's pool is 0 (from {}), which places no session on a slot",
            pool_size.from
        )));
    }
    let found = survey.slots.iter().find(|slot| slot.number == number);
    if let Some(slot) = found {
        if matches!(
            slot.state,
            SlotState::InUse { .. } | SlotState::Maintaining { .. }
        ) {
            return Err(held_slot(ask, &survey, slot, earlier));
        }
    }
    let taken = match found {
        Some(slot) => {
            if let Some(lender) = bound_lender(slot).filter(|lender| lender != ask.execution) {
                return Ok(Err(format!(
                    "slot {number} is bound to the execution checkout {}, not to this \
                     request's {}",
                    lender.display(),
                    ask.execution.display()
                )));
            }
            match &slot.state {
                SlotState::Broken { .. } => recreate(slot, ask)?,
                _ => match lock::try_exclusive(&workspace::occupancy_identity(&slot.dir))? {
                    None => None,
                    Some(held) => match occupants(slot) {
                        pids if pids.is_empty() => Some(Taken {
                            number,
                            dir: slot.dir.clone(),
                            cut: Cut::Warm,
                            held,
                        }),
                        pids => {
                            return Ok(Err(format!(
                                "processes {pids:?} are still working inside slot {number}"
                            )))
                        }
                    },
                },
            }
            .ok_or_else(|| format!("slot {number} is held by another placement or a prune"))
        }
        None if number > pool_size.value
            || u32::try_from(survey.slots.len()).unwrap_or(u32::MAX) >= pool_size.value =>
        {
            Err(format!(
                "slot {number} is gone, and the pool of {} is {} (from {}) with {} slot(s) \
                 standing, so it admits no slot {number}",
                ask.resolution.key,
                pool_size.value,
                pool_size.from,
                survey.slots.len()
            ))
        }
        None => cut_at(&survey, ask, number)?
            .ok_or_else(|| format!("slot {number} was cut by another open first")),
    };
    Ok(taken.map(|taken| Placement::Slot {
        number: taken.number,
        dir: taken.dir.clone(),
        cut: taken.cut,
        _held: taken.held,
        _serial: serial,
    }))
}

/// Whether an identity whose sessions are placed on its pool admits one more under
/// `runs/` now, for a session reusing the run root an earlier one worked in: the
/// placement, holding the pool's serialization through the record's save, or why not.
pub(crate) fn place_run_root(ask: &Ask<'_>) -> Result<std::result::Result<Placement, String>> {
    let _reads = crate::checkout_reads::teardown(&ask.resolution.key)?;
    let pool = pool_dir(ask.identity_root);
    crate::home::ensure_dir(&pool)?;
    let serial = placement_turn(&pool)?;
    let survey = survey(&ask.resolution.key, &pool)?;
    let overflow_in_use = u32::try_from(survey.overflow().len()).unwrap_or(u32::MAX);
    if ask.resolved.overflow.value.admits(overflow_in_use) {
        return Ok(Ok(Placement::RunRoot {
            _serial: Some(serial),
        }));
    }
    Ok(Err(format!(
        "the overflow of {} is {} (from {}) with {overflow_in_use} in use, so it admits no \
         run root now",
        ask.resolution.key, ask.resolved.overflow.value, ask.resolved.overflow.from
    )))
}

/// The refusal of a request waiting on slot `slot`, which an open session or a live
/// maintenance run holds: [`exhausted`]'s, led by which slot it waits on and who holds
/// it.
fn held_slot(ask: &Ask<'_>, survey: &Survey, slot: &Surveyed, earlier: &SessionToken) -> Error {
    let holder = match &slot.state {
        SlotState::InUse { session } => match survey
            .open
            .iter()
            .find(|record| *record.token == *session.0)
        {
            Some(record) => describe(record),
            None => format!("session {}", session.0),
        },
        SlotState::Maintaining { pid, since } => {
            format!("a maintenance run, pid {pid}, since {since}")
        }
        _ => "nothing".to_owned(),
    };
    let rest = match exhausted(ask, survey) {
        Error::PoolExhausted { reason } => reason,
        other => other.to_string(),
    };
    Error::PoolExhausted {
        reason: format!(
            "slot {number}, where session {earlier} worked, is held by {holder}; this open \
             waits for it to be returned — open again once it is. {rest}",
            number = slot.number,
            earlier = earlier.0,
        ),
    }
}

/// The processes still working inside an idle slot an open would otherwise take.
///
/// A slot whose last session closed without returning it — a publication closes the
/// record, and `session close` returns the tree afterwards — may still have that
/// session's worker inside; the same census the close refuses on is what an open
/// passes it over for. A returned slot is not asked: nothing of a session is left in
/// it to be working on.
fn occupants(slot: &Surveyed) -> Vec<u32> {
    match returned(&slot.worktree()) {
        true => Vec::new(),
        false => processes::holding(&slot.dir)
            .iter()
            .map(|holder| holder.pid().number())
            .collect(),
    }
}

/// The lender a slot is bound to: its record's, or — where the record could not be
/// read — the checkout its clone borrows objects from.
fn bound_lender(slot: &Surveyed) -> Option<PathBuf> {
    slot.lender()
        .map(Path::to_path_buf)
        .or_else(|| lender_of(&slot.clone_dir()))
}

/// How one slot nobody is in stands for a request lending from `execution`, judged
/// exactly as [`take_idle`] and [`recreate_broken`] judge it.
enum Fit {
    /// An idle slot of this lender with nothing inside it: taken warm.
    Idle,
    /// A broken slot this request would recreate in place as it takes it.
    Recreated(Ineligibility),
    /// A slot this request never takes.
    Refused(Ineligibility),
}

/// The fit of one slot for a request, or `None` for one a session or a maintenance run
/// holds, which no request takes and the capacity counts on its own.
fn fit(slot: &Surveyed, execution: &Path) -> Option<Fit> {
    match &slot.state {
        SlotState::InUse { .. } | SlotState::Maintaining { .. } => None,
        SlotState::Idle => Some(match slot.lender() {
            Some(lender) if lender != execution => Fit::Refused(Ineligibility::OtherLender {
                execution_checkout: lender.to_path_buf(),
            }),
            _ => match occupants(slot) {
                pids if pids.is_empty() => Fit::Idle,
                pids => Fit::Refused(Ineligibility::HeldByProcess { pids }),
            },
        }),
        SlotState::Broken { reason } => Some(match bound_lender(slot) {
            Some(lender) if lender != execution => Fit::Refused(Ineligibility::OtherLender {
                execution_checkout: lender,
            }),
            Some(_) => Fit::Recreated(Ineligibility::Broken {
                detail: reason.clone(),
            }),
            None => Fit::Recreated(Ineligibility::NoLender {
                detail: reason.clone(),
            }),
        }),
    }
}

/// The checkout a slot's clone borrows its objects from, read off the clone itself
/// for a slot whose record cannot say.
///
/// A shared clone records its lender's object store in `objects/info/alternates`,
/// which for a checkout is `<checkout>/.git/objects`; anything else there is not a
/// lender this crate can name, and answers `None`.
///
/// Git records the path in the plain spelling it was handed (`git::git_path`), which
/// on Windows is not the verbatim one `canonicalize` gives every registered checkout,
/// so the path is canonicalized where it still resolves: compared unconverted, a
/// broken slot was never its own lender's on Windows, and the open passed it over.
pub(crate) fn lender_of(clone: &Path) -> Option<PathBuf> {
    let alternates = git::objects_dir(clone).ok()?.join("info/alternates");
    let recorded = std::fs::read_to_string(alternates).ok()?;
    let objects = PathBuf::from(recorded.lines().next()?.trim());
    let objects = std::fs::canonicalize(&objects).unwrap_or(objects);
    let git_dir = objects
        .file_name()
        .is_some_and(|name| name == "objects")
        .then(|| objects.parent())
        .flatten()?;
    git_dir
        .file_name()
        .is_some_and(|name| name == ".git")
        .then(|| git_dir.parent().map(Path::to_path_buf))
        .flatten()
}

/// A new slot at the lowest free number.
///
/// `create_dir` rather than `create_dir_all`, so a number two placements race for is
/// taken by exactly one of them and the other moves on to the next.
fn cut_new(survey: &Survey, ask: &Ask<'_>) -> Result<Taken> {
    let mut number: u32 = 1;
    loop {
        if survey.slots.iter().any(|slot| slot.number == number) {
            number += 1;
            continue;
        }
        let dir = survey.pool.join(number.to_string());
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                number += 1;
                continue;
            }
            Err(e) => return Err(error::at("create", &dir)(e)),
        }
        let held = lock::try_exclusive(&workspace::occupancy_identity(&dir))?.ok_or_else(|| {
            error::invalid(format!(
                "the new slot {} is already occupied before it was cut",
                dir.display()
            ))
        })?;
        write_record(&dir, &fresh_record(number, ask))?;
        return Ok(Taken {
            number,
            dir,
            cut: Cut::Fresh,
            held,
        });
    }
}

/// A new slot at exactly `number`, or `None` where another open cut it first.
fn cut_at(survey: &Survey, ask: &Ask<'_>, number: u32) -> Result<Option<Taken>> {
    let dir = survey.pool.join(number.to_string());
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(None),
        Err(e) => return Err(error::at("create", &dir)(e)),
    }
    let Some(held) = lock::try_exclusive(&workspace::occupancy_identity(&dir))? else {
        return Ok(None);
    };
    write_record(&dir, &fresh_record(number, ask))?;
    Ok(Some(Taken {
        number,
        dir,
        cut: Cut::Fresh,
        held,
    }))
}

fn fresh_record(number: u32, ask: &Ask<'_>) -> SlotRecord {
    SlotRecord {
        version: SLOT_VERSION,
        number,
        identity: ask.resolution.key.clone(),
        execution_checkout: ask.execution.to_path_buf(),
        created: Timestamp::now(),
        maintaining: None,
        last_maintained: None,
        last_outcome: None,
    }
}

/// The slot the most recent closed session of this identity on `branch` used, when
/// there is one: a retry pinned to a preserved branch goes back where its predecessor
/// built.
fn last_slot_of(identity: &str, branch: &Ref) -> Result<Option<u32>> {
    let mut newest: Option<(std::time::SystemTime, u32)> = None;
    for record in workspace::all()? {
        let Some(number) = record.slot else {
            continue;
        };
        if record.identity != identity
            || record.branch != *branch
            || record.state != Lifecycle::Closed
        {
            continue;
        }
        let written = workspace::record_path(&record.token)
            .ok()
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(std::time::UNIX_EPOCH);
        if newest.is_none_or(|(when, _)| written > when) {
            newest = Some((written, number));
        }
    }
    Ok(newest.map(|(_, number)| number))
}

/// Whether one slot is idle now: no open session record names it and no live
/// maintenance claims it — the one proof a placement takes a slot on.
pub(crate) fn is_idle(identity: &str, slot: &Path) -> Result<bool> {
    let Some(pool) = slot.parent() else {
        return Ok(false);
    };
    Ok(survey(identity, pool)?
        .slots
        .iter()
        .any(|surveyed| surveyed.dir == slot && surveyed.state == SlotState::Idle))
}

/// Whether a slot's worktree stands as a return leaves it: detached, and clean.
pub(crate) fn returned(worktree: &Path) -> bool {
    git::current_branch(worktree).is_ok_and(|branch| branch == workspace::DETACHED_HEAD)
        && git::is_dirty(worktree).is_ok_and(|dirty| !dirty)
}

/// Why no session can be placed now: the identity, the resolved limits with their
/// sources, and every holder — the way the close's occupancy refusal names processes.
fn exhausted(ask: &Ask<'_>, survey: &Survey) -> Error {
    let resolved = ask.resolved;
    let slots = survey.slots.len();
    let idle = survey.count(|state| *state == SlotState::Idle);
    let in_use = survey.count(|state| matches!(state, SlotState::InUse { .. }));
    let maintaining = survey.count(|state| matches!(state, SlotState::Maintaining { .. }));
    let overflow = survey.overflow();
    let mut holders: Vec<String> = Vec::new();
    for slot in &survey.slots {
        match &slot.state {
            SlotState::InUse { session } => {
                let held = survey
                    .open
                    .iter()
                    .find(|record| *record.token == *session.0);
                holders.push(match held {
                    Some(record) => format!("slot {}: {}", slot.number, describe(record)),
                    None => format!("slot {}: session {}", slot.number, session.0),
                });
            }
            SlotState::Maintaining { pid, since } => holders.push(format!(
                "slot {}: a maintenance run, pid {pid}, since {since}",
                slot.number
            )),
            SlotState::Idle => holders.push(format!(
                "slot {}: idle, bound to {}",
                slot.number,
                slot.lender()
                    .map(|lender| lender.display().to_string())
                    .unwrap_or_else(|| "(unknown)".to_owned())
            )),
            SlotState::Broken { reason } => {
                holders.push(format!("slot {}: broken — {reason}", slot.number));
            }
        }
    }
    for record in &overflow {
        holders.push(format!("under runs/: {}", describe(record)));
    }
    let file = workspaces::default_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "$ONEVCS_HOME/workspaces.yml".to_owned());
    Error::PoolExhausted {
        reason: format!(
            "no session of {identity} can be placed now: its pool is {pool} (from {pool_from}) — \
             {slots} created, {idle} idle, {in_use} in use, {maintaining} maintaining — and its \
             overflow is {overflow} (from {overflow_from}) with {overflow_in_use} in use. \
             {holding}. Close a session, raise pool or overflow for this identity in {file}, \
             or open this one with `--overflow unlimited`",
            identity = ask.resolution.key,
            pool = resolved.pool.value,
            pool_from = resolved.pool.from,
            overflow = resolved.overflow.value,
            overflow_from = resolved.overflow.from,
            overflow_in_use = overflow.len(),
            holding = match holders.is_empty() {
                true => "Nothing holds it".to_owned(),
                false => format!("Held by: {}", holders.join("; ")),
            },
        ),
    }
}

/// One holder, as the refusal names it: token, branch, worktree, owner pid, liveness.
fn describe(record: &Record) -> String {
    format!(
        "session {} on {:?} in {}, opened by pid {} ({})",
        record.token,
        record.branch,
        record.worktree.display(),
        record.owner_pid,
        record.liveness().as_str(),
    )
}

/// Which slot, if any, `request` resolves to as its request-level view: the identity,
/// its execution checkout, and the resolved policy.
struct Asked {
    resolution: Resolution,
    execution: PathBuf,
    resolved: Resolved,
    identity_root: PathBuf,
}

fn asked(request: &SessionRequest) -> Result<Asked> {
    let registry = store::load()?;
    let resolution = store::resolve(&registry, &request.repo)?;
    let execution = workspace::execution_checkout(
        &registry,
        &resolution,
        request.execution_checkout.as_deref(),
    )?;
    let resolved = workspaces::resolve_for(
        &resolution,
        Overrides {
            pool: request.pool,
            overflow: request.overflow,
        },
    )?;
    let identity_root = workspace::identity_dir(&resolution.key)?;
    Ok(Asked {
        resolution,
        execution,
        resolved,
        identity_root,
    })
}

/// The capacity one request meets, read the way `open` reads it: every slot judged by
/// the [`fit`] a placement takes it on, so a slot this answer counts is one the open
/// would be placed on and a slot it would pass over is named with why.
fn capacity_of(asked: &Asked, survey: &Survey, request: &SessionRequest) -> WorkspaceCapacity {
    let resolved = &asked.resolved;
    let slots = u32::try_from(survey.slots.len()).unwrap_or(u32::MAX);
    let in_use = survey.count(|state| matches!(state, SlotState::InUse { .. }));
    let maintaining = survey.count(|state| matches!(state, SlotState::Maintaining { .. }));
    let overflow_in_use = u32::try_from(survey.overflow().len()).unwrap_or(u32::MAX);
    // What the next open finds after the shed it performs first: exactly the slots
    // the shed would remove are gone — never one it keeps for what it retains — and
    // the rest stay.
    let shed: Vec<u32> = sheddable(survey, resolved.file_pool, &asked.execution)
        .iter()
        .map(|slot| slot.number)
        .collect();
    let mut idle: u32 = 0;
    let mut takeable_after: u32 = 0;
    let mut ineligible = Vec::new();
    for slot in &survey.slots {
        let taken = match fit(slot, &asked.execution) {
            None => continue,
            Some(Fit::Idle) => {
                idle += 1;
                true
            }
            Some(Fit::Recreated(reason)) => {
                ineligible.push(IneligibleSlot {
                    number: slot.number,
                    reason,
                });
                true
            }
            Some(Fit::Refused(reason)) => {
                ineligible.push(IneligibleSlot {
                    number: slot.number,
                    reason,
                });
                false
            }
        };
        if taken && !shed.contains(&slot.number) {
            takeable_after += 1;
        }
    }
    let slots_after = slots.saturating_sub(u32::try_from(shed.len()).unwrap_or(u32::MAX));
    let can_create = resolved.pool.value.saturating_sub(slots_after);
    let admits = match resolved.pool.value {
        0 => resolved.overflow.value.headroom(overflow_in_use),
        _ => match resolved.overflow.value.headroom(overflow_in_use) {
            Bound::Unlimited => Bound::Unlimited,
            Bound::Bounded(room) => Bound::Bounded(
                takeable_after
                    .saturating_add(can_create)
                    .saturating_add(room),
            ),
        },
    };
    let admitted = resumes(asked, request)
        || (resolved.pool.value > 0 && (takeable_after > 0 || can_create > 0))
        || resolved.overflow.value.admits(overflow_in_use);
    // A request reusing a slot somebody holds waits for that slot, whatever else the
    // identity has free: its open is refused until the holder closes.
    let held = request
        .worktree_of
        .as_ref()
        .filter(|_| resolved.pool.value > 0)
        .and_then(|token| {
            let Earlier::Slot { number } = earlier(&asked.resolution, &asked.identity_root, token)
            else {
                return None;
            };
            survey
                .slots
                .iter()
                .find(|slot| slot.number == number)
                .and_then(|slot| match &slot.state {
                    SlotState::InUse { session } => Some(Some(session.clone())),
                    SlotState::Maintaining { .. } => Some(None),
                    _ => None,
                })
        });
    let (admits, admitted, waiting_on) = match held {
        Some(holder) => (Bound::Bounded(0), false, holder),
        None => (admits, admitted, None),
    };
    WorkspaceCapacity {
        identity: asked.resolution.key.clone(),
        pool: resolved.pool.value,
        slots,
        idle,
        in_use,
        maintaining,
        overflow: resolved.overflow.value,
        overflow_in_use,
        admits,
        admitted,
        ineligible,
        waiting_on,
    }
}

/// Whether `open` would resume an open session for the request's pinned branch rather
/// than place one, asked through `open`'s own resume: the one matching record, and its
/// shared lease takeable — a session somebody holds exclusively is not resumed, so it
/// is not admitted either. The take is dropped as soon as it is answered.
///
/// The base is the request's, or the root the open resolves; one this host cannot
/// name is an open that is refused before it could resume anything.
fn resumes(asked: &Asked, request: &SessionRequest) -> bool {
    let Some(pinned) = request.branch.as_deref() else {
        return false;
    };
    let base = match request.base.as_deref() {
        Some(base) => base.to_owned(),
        None => match git::default_branch(&asked.execution, "origin") {
            Ok(base) => base,
            Err(_) => return false,
        },
    };
    let (Ok(pinned), Ok(base)) = (Ref::try_from(pinned.to_owned()), Ref::try_from(base)) else {
        return false;
    };
    workspace::resumable(&asked.resolution, Some(&pinned), &base, &asked.execution)
        .is_ok_and(|held| held.is_some())
}

/// How many sessions the request's identity admits right now, and whether the request
/// itself would be placed.
pub fn workspace_capacity(request: &SessionRequest) -> Result<WorkspaceCapacity> {
    let asked = asked(request)?;
    let _reads = crate::checkout_reads::identity(&asked.resolution.key)?;
    let survey = survey(&asked.resolution.key, &pool_dir(&asked.identity_root))?;
    Ok(capacity_of(&asked, &survey, request))
}

/// The pool of one repository: its capacity with no per-open override, and every slot.
pub fn pool_status(repo: &str) -> Result<PoolStatus> {
    let request = SessionRequest {
        placement: crate::Placement::Shared,
        resume_bundle: None,
        repo: repo.to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of: None,
    };
    let asked = asked(&request)?;
    let _reads = crate::checkout_reads::identity(&asked.resolution.key)?;
    let survey = survey(&asked.resolution.key, &pool_dir(&asked.identity_root))?;
    Ok(PoolStatus {
        maintenance: crate::repository_config::resolve(&asked.resolution, &asked.resolved),
        capacity: capacity_of(&asked, &survey, &request),
        slots: survey.slots.iter().map(Surveyed::status).collect(),
    })
}

/// Remove every slot of one repository nobody is in — idle, or broken — whose clone
/// retains no branch, and say why each other one was kept.
///
/// A broken slot goes the way an idle one does because it is takeable the way an idle
/// one is: the next open would recreate it in place, and what that recreation keeps is
/// exactly the retained branch that keeps a slot here.
pub fn pool_prune(repo: &str) -> Result<PruneReport> {
    let request = SessionRequest {
        placement: crate::Placement::Shared,
        resume_bundle: None,
        repo: repo.to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of: None,
    };
    let asked = asked(&request)?;
    let _reads = crate::checkout_reads::teardown(&asked.resolution.key)?;
    let pool = pool_dir(&asked.identity_root);
    let mut report = PruneReport {
        removed: Vec::new(),
        kept: Vec::new(),
    };
    if !pool.is_dir() {
        return Ok(report);
    }
    // Serialized against placement, so a slot this is removing is not one an open is
    // in the middle of taking.
    let _serial = placement_turn(&pool)?;
    let survey = survey(&asked.resolution.key, &pool)?;
    for slot in &survey.slots {
        if let Some(why) = keeps(slot, &asked.resolution.publication) {
            report.kept.push((slot.number, why));
            continue;
        }
        match remove(slot) {
            Ok(()) => report.removed.push(slot.number),
            Err(why) => report.kept.push((slot.number, why)),
        }
    }
    Ok(report)
}
