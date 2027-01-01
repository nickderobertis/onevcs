//! What only a Full recovery row shows, kept beside the decision record.
//!
//! A Full row is a recorded decision and three things worked out from the branch's own
//! commits beyond its base: a provenance marker this host does not read, the change base
//! they record, and whether they remove more than they add. Two commits and the trailer
//! prefix decide all three, so they are kept under those and worked out again only when one
//! of them is another. Why the branch stopped is said afresh at every read, since the
//! sessions and streams that say it move without the branch.
//!
//! One file per identity under `$ONEVCS_HOME/decisions/shown-v1/`. The decision record is
//! `decisions/v1/`, whose files every build that shares a state root reads and writes; this
//! is beside it rather than in it, so an earlier build never opens one.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::git::ObjectId;
use crate::rules::TrailerPrefix;
use crate::session::{NetNegative, Recoverable};
use crate::workspace::Ref;
use crate::{home, ids};

const VERSION: u32 = 1;

/// What the commits of one copy say beyond the decision about it.
// llmlint: ignore[invalid_states_unrepresentable] `change_base` is the row's own field of that
// name and type, kept as the commits spelled it: the public `PreservedBranch` fixes it as the
// recorded text, which a reader checks where it acts on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Shown {
    /// The first trailer prefix its markers were written under that this host does not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unrecognized: Option<TrailerPrefix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) change_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) net_negative: Option<NetNegative>,
}

/// One copy's [`Shown`], under everything that decides it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    branch: Ref,
    checkout: PathBuf,
    tip: ObjectId,
    /// The base commit it was compared with.
    against: ObjectId,
    /// The trailer the host's configured prefix spells, which says which markers it reads.
    read_under: String,
    shown: Shown,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    identity: String,
    rows: Vec<Kept>,
}

/// What a scan answers about the rows it is completing.
pub(crate) trait Rows {
    /// What the row's branch is compared with now.
    fn against(&self, row: &Recoverable) -> Result<String>;
    fn read_under(&self) -> &str;
    fn derive(&self, row: &Recoverable, against: &str) -> Result<Shown>;
    /// Why the work stopped, as its sessions, streams and decision say now.
    fn stopped(&self, row: &Recoverable, shown: &Shown) -> String;
}

/// A branch's copies, each checkout with the tip it holds.
// llmlint: ignore[invalid_states_unrepresentable] the scan's own listing, lent as it holds it:
// names and tips git just printed, compared here with values that were checked.
type Copies = BTreeMap<String, Vec<(PathBuf, String)>>;

/// Say what only a Full row does in each of `rows`, the rows of `identity` a decision
/// answered. One that already says why nothing could be decided about it says no more.
///
/// `held` is every copy this read listed, where it listed them all: what is kept of any
/// other is dropped as the file is written.
pub(crate) fn complete(
    identity: &str,
    writing: bool,
    held: Option<&Copies>,
    rows: Vec<&mut Recoverable>,
    scan: &impl Rows,
) -> Result<()> {
    let rows: Vec<&mut Recoverable> = rows
        .into_iter()
        .filter(|row| row.stopped_because.is_empty())
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let path = home::root()?
        .join("decisions/shown-v1")
        .join(format!("{}.json", ids::digest(identity)));
    let mut kept = stored(&path, identity);
    let mut learned = false;
    for row in rows {
        let copy = (row.branch.branch.clone(), row.checkout.clone());
        let against = crate::checkout_reads::unturned(|| scan.against(row))?;
        let tip = row.tip.as_deref().and_then(ObjectId::parse);
        // Compared with a ref rather than a commit, what it says is not fixed.
        let compared = ObjectId::parse(&against);
        let known = kept.get(&copy).filter(|known| {
            Some(&known.tip) == tip.as_ref()
                && Some(&known.against) == compared.as_ref()
                && known.read_under == scan.read_under()
        });
        let shown = match known {
            Some(known) => known.shown.clone(),
            None => {
                let shown = scan.derive(row, &against)?;
                let branch = Ref::try_from(row.branch.branch.clone());
                if let (Some(tip), Some(against), Ok(branch)) = (tip, compared, branch) {
                    learned = true;
                    kept.insert(
                        copy,
                        Kept {
                            branch,
                            checkout: row.checkout.clone(),
                            tip,
                            against,
                            read_under: scan.read_under().to_owned(),
                            shown: shown.clone(),
                        },
                    );
                }
                shown
            }
        };
        row.stopped_because = scan.stopped(row, &shown);
        row.branch.change_base = shown.change_base;
        row.net_negative = shown.net_negative;
    }
    if writing && learned {
        if let Some(held) = held {
            kept.retain(|(branch, checkout), known| {
                held.get(branch).is_some_and(|copies| {
                    copies
                        .iter()
                        .any(|(at, tip)| at == checkout && *tip == *known.tip.as_str())
                })
            });
        }
        let document = Document {
            version: VERSION,
            identity: identity.to_owned(),
            rows: kept.into_values().collect(),
        };
        // Best effort, as the record is: what is not kept is worked out again.
        if let Ok(body) = serde_json::to_string(&document) {
            let _ = home::atomic_write(&path, &format!("{}\n{body}", ids::digest(&body)));
        }
    }
    Ok(())
}

/// What is kept for `identity`, by branch and checkout. A file that is missing, torn or of
/// another shape keeps nothing.
fn stored(path: &std::path::Path, identity: &str) -> BTreeMap<(String, PathBuf), Kept> {
    let found = || {
        let raw = std::fs::read_to_string(path).ok()?;
        let (digest, body) = raw.split_once('\n')?;
        (ids::digest(body) == digest)
            .then(|| serde_json::from_str::<Document>(body).ok())
            .flatten()
            .filter(|found| found.version == VERSION && found.identity == identity)
    };
    found()
        .into_iter()
        .flat_map(|document| document.rows)
        .map(|kept| ((kept.branch.to_string(), kept.checkout.clone()), kept))
        .collect()
}
