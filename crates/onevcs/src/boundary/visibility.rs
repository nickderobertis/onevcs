//! Which repositories are public, as recorded, overridden, and refreshed.
//!
//! Three sources, in one order. A rule's `visibility:` is the operator's statement
//! and wins outright — the host is not asked over it. Otherwise the host's answer,
//! probed at every write that could reach a public destination and recorded in the
//! registry with when it was asked. A probe the host refuses — a repository this
//! credential cannot read — records [`Visibility::Unknown`] rather than keeping a
//! stale answer, and unknown is private: nothing about a failure is read as
//! permission. A probe the host did not answer at all — rate limited, failing, or out
//! of reach — says nothing about the repository, so it records nothing, and the write
//! that asked is held until the host answers rather than screened on a guess.
//!
//! A local-only repository has no host to ask, so it is never probed and stays
//! unknown unless a rule says otherwise.
//!
//! A caller that only *reads* a visibility is answered from the host's recorded answer
//! for a day ([`may_use`]). No write is: what this crate itself publishes, exports or
//! posts is screened by [`screening`] and [`refresh`], which ask.

use std::path::Path;
use std::time::{Duration, SystemTime};

use super::{Observation, Visibility};
use crate::error::Result;
use crate::gh::Unanswered;
use crate::host::Hosting;
use crate::policy::{self, RulesSource};
use crate::registry::{Identity, Registry};
use crate::rules::RulesFile;
use crate::store;

/// How long a host's answer is used again by every command sharing this state root: one
/// day, by the user's ruling.
const KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether an answer the host gave `age` ago, that a repository is `visibility`, may be
/// used without asking again.
///
/// The one place this is decided. The day holds in both directions; a rule that held
/// them apart — a private answer asked again sooner, because what is written to a
/// repository made public since is not screened — would be one arm here.
fn may_use(visibility: Visibility, age: Duration) -> bool {
    match visibility {
        Visibility::Public | Visibility::Private => age < KEPT_FOR,
        Visibility::Unknown => false,
    }
}

/// The answer the host gave about `identity` that may still be used at `now`. Only a
/// host's answer is one: never what a rule set, and never one dated after `now`, whose age
/// nobody can say.
fn kept(identity: &Identity, now: SystemTime) -> Option<Visibility> {
    if identity.observation != Observation::Host {
        return None;
    }
    let given = crate::ids::instant_of(identity.observed_at.as_deref()?)?;
    let age = now.duration_since(given).ok()?;
    may_use(identity.visibility, age).then_some(identity.visibility)
}

/// Whether a read may be answered from what this host already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reuse {
    /// From the host's kept answer, where [`may_use`] allows it.
    Kept,
    /// Never: the host is asked whatever is kept.
    Nothing,
}

/// What is known of one identity's visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// A rule declares it.
    Declared(Visibility),
    /// The host's kept answer.
    Kept(Visibility),
    /// What the host just said.
    Asked(Visibility),
    /// There is no host to ask, and no rule.
    Unhosted,
    /// The host has not answered: not asked yet, or asked and silent.
    Unasked,
}

impl Known {
    pub fn visibility(self) -> Visibility {
        match self {
            Known::Declared(visibility) | Known::Kept(visibility) | Known::Asked(visibility) => {
                visibility
            }
            Known::Unhosted | Known::Unasked => Visibility::Unknown,
        }
    }
}

/// A visibility to record, and where it came from.
pub type Learned = (Visibility, Observation);

/// What is known of `key` without asking anybody, and what of it is still to be recorded:
/// a declared visibility the registry does not hold as an override yet.
pub fn known(
    registry: &Registry,
    file: &RulesFile,
    source: &RulesSource,
    key: &str,
    reuse: Reuse,
) -> (Known, Option<Learned>) {
    let identity = registry.identities.get(key);
    let checkout = checkout_of(registry, key).unwrap_or(Path::new(""));
    if let Some(declared) = declared(file, source, key, checkout) {
        let override_ = (declared, Observation::Override);
        let held = identity.map(|identity| (identity.visibility, identity.observation));
        return (
            Known::Declared(declared),
            (held != Some(override_)).then_some(override_),
        );
    }
    if crate::gh::slug(key).is_none() {
        return (Known::Unhosted, None);
    }
    let kept = match reuse {
        Reuse::Kept => identity.and_then(|identity| kept(identity, SystemTime::now())),
        Reuse::Nothing => None,
    };
    (kept.map_or(Known::Unasked, Known::Kept), None)
}

/// The visibility of the repository `repo` names — an identity key, alias, origin URL or
/// path — for a caller that only reads it: a rule's, else the host's kept answer where
/// `reuse` admits one, else the host's, asked now and recorded.
pub fn inspect_named(hosting: &dyn Hosting, repo: &str, reuse: Reuse) -> Result<Visibility> {
    let registry = store::load()?;
    let key = store::resolve(&registry, repo)?.key;
    let (file, source) = policy::load(&registry)?;
    let (known, learned) = known(&registry, &file, &source, &key, reuse);
    if known == Known::Unasked {
        return refresh(hosting, &key);
    }
    record(
        &learned
            .map(|learned| (key, learned))
            .into_iter()
            .collect::<Vec<_>>(),
    )?;
    Ok(known.visibility())
}

/// The visibility a rule declares for one identity, where one does.
pub fn declared(
    file: &RulesFile,
    _source: &RulesSource,
    key: &str,
    checkout: &Path,
) -> Option<Visibility> {
    let normalized = store::normalize(key);
    // From the rules alone, so a repository's own declaration — readable or not —
    // can neither set nor withhold what the host says about its visibility.
    policy::declared_visibility(file, &normalized, checkout).map(Visibility::from)
}

/// An identity's visibility as this host currently holds it: a rule's, else the
/// recorded one. Not yet [`effective`](Visibility::effective).
pub fn recorded(identity: &Identity, declared: Option<Visibility>) -> Visibility {
    declared.unwrap_or(identity.visibility)
}

/// The checkout of `key` a rule's `path` is matched against: its first, by alias.
pub fn checkout_of<'r>(registry: &'r Registry, key: &str) -> Option<&'r Path> {
    registry
        .checkouts
        .values()
        .find(|checkout| checkout.identity == key)
        .map(|checkout| checkout.path.as_path())
}

/// Refresh the visibility of the repository `repo` names — an identity key, alias,
/// origin URL or path — and answer it.
pub fn refresh_named(hosting: &dyn Hosting, repo: &str) -> Result<Visibility> {
    let registry = store::load()?;
    let resolution = store::resolve(&registry, repo)?;
    refresh(hosting, &resolution.key)
}

/// Refresh one identity's visibility at a write boundary, record it, and answer it.
///
/// A declared visibility is recorded as an override and the host is not asked. A
/// hosted identity is asked; its answer is recorded with the moment, and a refusal is
/// recorded as unknown. A request the host did not answer is answered unknown and
/// records nothing, so what it last said stands. A local-only identity is left as it
/// is.
pub fn refresh(hosting: &dyn Hosting, key: &str) -> Result<Visibility> {
    Ok(refreshed(hosting, key)?.visibility())
}

/// What a write to one destination is owed before it goes ahead.
#[derive(Debug)]
pub enum Screening {
    /// It may reach a public repository: screen it.
    Screened,
    /// It is verified not public: let it through.
    Unscreened,
    /// The host did not answer whether it is public: hold it, unscreened and unwritten,
    /// until the host answers.
    Unanswered(Unanswered),
}

/// What a write to `key` is owed: refresh its visibility, and screen it unless it is
/// *verified* not public.
///
/// A rule's declared visibility is the operator's statement and decides outright; a
/// host that answered decides next. A hosted identity the host refused to say about,
/// or a host this build cannot ask, is recorded unknown, which is private for every
/// other purpose, and is screened all the same: a write that could reach a public
/// repository is never let through unchecked because its visibility could not be
/// confirmed. One the host did not answer for at all is held: screening it then would
/// read every repository whose answer was lost as private, the destination's own name
/// included. A local-only identity has no host and stays private unless a rule says
/// otherwise.
pub fn screening(hosting: &dyn Hosting, key: &str) -> Result<Screening> {
    let hosted = store::normalize(key).hosted.is_some();
    Ok(match refreshed(hosting, key)? {
        Refreshed::Unanswered(unanswered) => Screening::Unanswered(unanswered),
        Refreshed::Answered(visibility) if visibility.effective() != Visibility::Public => {
            Screening::Unscreened
        }
        Refreshed::Unconfirmed(visibility)
            if visibility.effective() != Visibility::Public && !hosted =>
        {
            Screening::Unscreened
        }
        Refreshed::Answered(_) | Refreshed::Unconfirmed(_) => Screening::Screened,
    })
}

/// Whether a write to `key` that may ask the host nothing must be screened — a
/// publication that defers its checks.
///
/// [`screening`] without the probe: a rule's declared visibility decides
/// outright, and otherwise the answer the host last gave, as this host recorded it at
/// an earlier write. An identity with no recorded answer — never asked, or a probe that
/// failed — is screened whenever it is hosted, which is the direction a write that
/// could reach a public repository is never let through in.
pub fn screens_writes_unasked(key: &str) -> Result<bool> {
    Ok(screens_writes_as_recorded(key)?.unwrap_or_else(|| store::normalize(key).hosted.is_some()))
}

/// Whether a write to `key` must be screened, asking the host only where this host
/// holds no answer to go on — a reply to a comment, which a busy review round makes
/// many of to one repository.
///
/// The answer [`screens_writes_unasked`] reads wherever it has one — a rule's, or the
/// host's answer recorded at an earlier write — and otherwise [`screening`], whose
/// probe records what it learns for the next write to read. A local-only identity is
/// never probed either way.
pub fn screening_unless_recorded(hosting: &dyn Hosting, key: &str) -> Result<Screening> {
    match screens_writes_as_recorded(key)? {
        Some(true) => Ok(Screening::Screened),
        Some(false) => Ok(Screening::Unscreened),
        None => screening(hosting, key),
    }
}

/// Whether a write to `key` must be screened by what this host already holds: a rule's
/// declared visibility, or an answer recorded at an earlier write. `None` where neither
/// is there — never asked, or a probe that failed.
fn screens_writes_as_recorded(key: &str) -> Result<Option<bool>> {
    let registry = store::load()?;
    let (file, source) = policy::load(&registry)?;
    let checkout = checkout_of(&registry, key)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    if let Some(declared) = declared(&file, &source, key, &checkout) {
        return Ok(Some(declared.effective() == Visibility::Public));
    }
    Ok(match registry.identities.get(key) {
        Some(identity)
            if !identity.observation.is_unknown() && !identity.visibility.is_unknown() =>
        {
            Some(identity.visibility.effective() == Visibility::Public)
        }
        _ => None,
    })
}

/// What refreshing one identity's visibility came to.
pub enum Refreshed {
    /// A rule or the host answered it.
    Answered(Visibility),
    /// Nothing confirmed it — no host to ask, a host this build cannot ask, or one
    /// that refused to say — and this is what is recorded.
    Unconfirmed(Visibility),
    /// The host did not answer, and what was recorded is left as it was.
    Unanswered(Unanswered),
}

impl Refreshed {
    pub fn visibility(&self) -> Visibility {
        match self {
            Refreshed::Answered(visibility) | Refreshed::Unconfirmed(visibility) => *visibility,
            Refreshed::Unanswered(_) => Visibility::Unknown,
        }
    }

    /// What a host's answer leaves to record: nothing where it did not answer.
    pub fn recorded(&self) -> Option<Learned> {
        match self {
            Refreshed::Answered(visibility) => Some((*visibility, Observation::Host)),
            Refreshed::Unconfirmed(_) => Some((Visibility::Unknown, Observation::Unknown)),
            Refreshed::Unanswered(_) => None,
        }
    }
}

/// What a host answered about one repository, read: an answer, a refusal, or no answer.
pub fn heard(answered: Result<Visibility>) -> Refreshed {
    if let Some(unanswered) = answered.as_ref().err().and_then(Unanswered::of) {
        return Refreshed::Unanswered(unanswered);
    }
    match answered {
        Ok(visibility) if !visibility.is_unknown() => Refreshed::Answered(visibility),
        _ => Refreshed::Unconfirmed(Visibility::Unknown),
    }
}

/// Ask the host that answers for `key` whether it is public. An identity it cannot be
/// asked about is refused.
pub fn asked_of(hosting: &dyn Hosting, key: &str) -> Result<Visibility> {
    let slug = crate::gh::slug(key)
        .ok_or_else(|| crate::error::invalid(format!("{key:?} has no host to ask")))?;
    let _about = crate::usage::about(key, None);
    hosting.for_repo(&slug)?.visibility()
}

/// Refresh one identity's visibility, and record what was learned.
fn refreshed(hosting: &dyn Hosting, key: &str) -> Result<Refreshed> {
    let registry = store::load()?;
    let (file, source) = policy::load(&registry)?;
    let checkout = checkout_of(&registry, key)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    if let Some(declared) = declared(&file, &source, key, &checkout) {
        record(&[(key.to_owned(), (declared, Observation::Override))])?;
        return Ok(Refreshed::Answered(declared));
    }
    if crate::gh::slug(key).is_none() {
        let recorded = registry
            .identities
            .get(key)
            .map(|identity| identity.visibility)
            .unwrap_or_default();
        return Ok(Refreshed::Unconfirmed(recorded));
    }
    let heard = heard(asked_of(hosting, key));
    if let Some(learned) = heard.recorded() {
        record(&[(key.to_owned(), learned)])?;
    }
    Ok(heard)
}

/// Write each identity's visibility and where it came from, stamped now — or, for an
/// unknown one, with no moment, since nothing was observed — in one write, and none where
/// nothing would change.
///
/// An identity a supplied implementation knows and this host never registered has nowhere
/// to be recorded, and is passed over.
pub fn record(learned: &[(String, Learned)]) -> Result<()> {
    if learned.is_empty() {
        return Ok(());
    }
    let registry = store::load()?;
    let moves = |(key, (_, observation)): &&(String, Learned)| {
        registry.identities.get(key).is_some_and(|identity| {
            !(observation.is_unknown()
                && identity.visibility.is_unknown()
                && identity.observation.is_unknown())
        })
    };
    let learned: Vec<_> = learned.iter().filter(moves).collect();
    if learned.is_empty() {
        return Ok(());
    }
    store::update(|registry| {
        for (key, (visibility, observation)) in learned {
            if let Some(identity) = registry.identities.get_mut(key) {
                identity.visibility = *visibility;
                identity.observation = *observation;
                identity.observed_at = match observation {
                    Observation::Unknown => None,
                    Observation::Host | Observation::Override => Some(crate::ids::timestamp()),
                };
            }
        }
        Ok(())
    })
}
