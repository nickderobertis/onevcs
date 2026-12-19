//! Whose quota a token spends, and the one lookup that learns it.
//!
//! `owners/<fingerprint>.json` is the whole memory of it, and it is written *before* a
//! request is sent, under a lock every report takes: so a report that dies, two that run
//! at once and one asked every minute all draw on the same three attempts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use onevcs_usage::{Credential, Fingerprint, RateLimitSource, Record};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::requests::{Purpose, Reply, Requests};
use super::{records, HOUR};
use crate::gh::HOST;
use crate::{gh, home, ids, lock, yaml};

const SCHEMA_VERSION: u32 = 1;
const ATTEMPTS: u8 = 3;

/// A token's fingerprint, ordered by its digits so that owners and tokens can be listed
/// in one order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(super) struct TokenId(Fingerprint);

impl TokenId {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The one a token itself has.
    fn of(token: &str) -> Option<Self> {
        let digits = ids::digest(token).get(..8)?.to_owned();
        digits.try_into().ok().map(Self)
    }
}

impl Ord for TokenId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for TokenId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One token as a record tells it apart, ordered by its fingerprint and then its type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(super) struct Token(Credential);

impl Token {
    pub fn id(&self) -> TokenId {
        TokenId(self.0.fingerprint.clone())
    }

    /// Its type as it was recorded, one this build does not know included.
    pub fn recorded_type(&self) -> &str {
        &self.0.token_type
    }

    fn key(&self) -> (&str, &str) {
        (self.0.fingerprint.as_str(), self.recorded_type())
    }
}

impl Ord for Token {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Token {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl From<&Credential> for Token {
    fn from(credential: &Credential) -> Self {
        Self(credential.clone())
    }
}

/// Who a window's calls are charged to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Owner {
    /// The account GitHub named for one or more personal tokens, by its id.
    Account(u64),
    /// One token nothing joins to another.
    Credential(Token),
    /// The calls whose token could not be read.
    Unidentified,
}

impl Owner {
    /// Whether this is one token that may belong to an account another owner also holds.
    pub fn account_is_unknown(&self) -> bool {
        match self {
            Self::Credential(token) => {
                token.recorded_type() == "unknown" || is_personal(token.recorded_type())
            }
            Self::Account(_) | Self::Unidentified => false,
        }
    }
}

/// Whether a token of this type is a person's own, and so may share an account's quota
/// with that person's other tokens.
fn is_personal(token_type: &str) -> bool {
    matches!(token_type, "classic-pat" | "fine-grained-pat" | "oauth")
}

/// An account as GitHub names one. Two tokens are joined by its `id`, so one that could
/// not be GitHub's is refused wherever it is read, from a response or from the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "NamedAccount")]
pub(super) struct Account {
    id: u64,
    login: String,
}

#[derive(Deserialize)]
struct NamedAccount {
    id: u64,
    login: String,
}

impl TryFrom<NamedAccount> for Account {
    type Error = &'static str;

    fn try_from(named: NamedAccount) -> Result<Self, Self::Error> {
        let NamedAccount { id, login } = named;
        let is_login = !login.is_empty() && login.bytes().all(|byte| byte.is_ascii_graphic());
        if id > 0 && is_login {
            Ok(Self { id, login })
        } else {
            Err("an account needs a positive id and a login")
        }
    }
}

/// One `owners/` file, as it is stored.
#[derive(Debug, Serialize, Deserialize)]
struct OwnerFile {
    schema_version: u32,
    #[serde(flatten)]
    state: State,
    attempts: u8,
    last_attempt_at: String,
}

/// What asking came to. `account` is null but where one is known, which is what a unit
/// reads and writes as.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
enum State {
    Known { account: Account },
    None { account: () },
    Pending { account: () },
}

/// What is known of one token's account.
enum Standing {
    Unasked,
    Known(Account),
    /// Final: GitHub named no account for it, or three attempts went unanswered.
    Closed,
    Pending {
        attempts: u8,
        last: OffsetDateTime,
    },
}

impl Standing {
    /// How many lookups have been sent, where another is due now.
    fn due(&self, now: OffsetDateTime) -> Option<u8> {
        match self {
            Self::Unasked => Some(0),
            Self::Pending { attempts, last } if (now - *last).whole_seconds() >= HOUR => {
                Some(*attempts)
            }
            _ => None,
        }
    }
}

fn file_of(root: &Path, fingerprint: &TokenId) -> PathBuf {
    root.join("owners")
        .join(format!("{}.json", fingerprint.as_str()))
}

/// What the store holds about `fingerprint`. A file this build cannot read is never asked
/// about again, because it may already stand for three requests: it is an `Err` naming
/// the file a person can delete.
fn standing(root: &Path, fingerprint: &TokenId) -> Result<Standing, String> {
    let path = file_of(root, fingerprint);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Standing::Unasked),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let unusable = |reason: String| {
        format!(
            "{} is not an account file this build reads ({reason}), so its token's account stays \
             unknown; delete it to have the account looked up again",
            path.display()
        )
    };
    let file: OwnerFile = serde_json::from_str(&text).map_err(|e| unusable(e.to_string()))?;
    if file.schema_version != SCHEMA_VERSION {
        return Err(unusable(format!("schema_version {}", file.schema_version)));
    }
    if !(1..=ATTEMPTS).contains(&file.attempts) {
        return Err(unusable(format!("attempts {}", file.attempts)));
    }
    let last = OffsetDateTime::parse(&file.last_attempt_at, &Rfc3339)
        .map_err(|e| unusable(e.to_string()))?;
    Ok(match file.state {
        State::Known { account } => Standing::Known(account),
        State::None { .. } => Standing::Closed,
        State::Pending { .. } if file.attempts == ATTEMPTS => Standing::Closed,
        State::Pending { .. } => Standing::Pending {
            attempts: file.attempts,
            last,
        },
    })
}

fn store(
    root: &Path,
    fingerprint: &TokenId,
    state: State,
    attempts: u8,
    at: OffsetDateTime,
) -> crate::Result<()> {
    let file = OwnerFile {
        schema_version: SCHEMA_VERSION,
        state,
        attempts,
        last_attempt_at: ids::stamp(at),
    };
    let text = serde_json::to_string(&file)
        .map_err(|e| crate::error::invalid(format!("cannot write an account file: {e}")))?;
    home::atomic_write(&file_of(root, fingerprint), &format!("{text}\n"))
}

/// The accounts GitHub has named for the tokens a report meets.
#[derive(Debug, Default)]
pub(super) struct Accounts {
    by_fingerprint: BTreeMap<TokenId, u64>,
    logins: BTreeMap<u64, String>,
    /// Account files that could not be read, each with what to do about it.
    pub warnings: Vec<String>,
}

impl Accounts {
    /// What the store already knows of every personal token in `records`.
    pub fn known<'a>(root: &Path, records: impl Iterator<Item = &'a Record>) -> Self {
        let mut accounts = Self::default();
        for fingerprint in personal_tokens(records) {
            match standing(root, &fingerprint) {
                Ok(Standing::Known(account)) => {
                    accounts.by_fingerprint.insert(fingerprint, account.id);
                    accounts.logins.insert(account.id, account.login);
                }
                Ok(_) => {}
                Err(warning) => accounts.warnings.push(warning),
            }
        }
        accounts
    }

    pub fn owner_of(&self, credential: Option<&Credential>) -> Owner {
        let Some(credential) = credential else {
            return Owner::Unidentified;
        };
        let token = Token::from(credential);
        let account = self
            .by_fingerprint
            .get(&token.id())
            .filter(|_| is_personal(token.recorded_type()));
        match account {
            Some(id) => Owner::Account(*id),
            None => Owner::Credential(token),
        }
    }

    pub fn login(&self, id: u64) -> &str {
        self.logins.get(&id).map_or("", String::as_str)
    }
}

fn personal_tokens<'a>(records: impl Iterator<Item = &'a Record>) -> BTreeSet<TokenId> {
    records
        .filter_map(|record| record.credential.as_ref())
        .filter(|credential| is_personal(&credential.token_type))
        .map(|credential| TokenId(credential.fingerprint.clone()))
        .collect()
}

/// Looks up the account of every personal token among `answered` — this machine's own
/// records of the windows being answered — that is due a lookup and that this process can
/// read.
pub(super) fn look_up<'a>(
    root: &Path,
    answered: impl Iterator<Item = &'a Record>,
    requests: &mut Requests,
    now: OffsetDateTime,
) -> crate::Result<()> {
    // A CI job's token is often one whose account nobody may ask about, and its summary
    // must cost the job nothing.
    if std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| !value.is_empty()) {
        return Ok(());
    }
    let is_due = |fingerprint: &TokenId| {
        standing(root, fingerprint).is_ok_and(|standing| standing.due(now).is_some())
    };
    let due: BTreeSet<TokenId> = personal_tokens(answered)
        .into_iter()
        .filter(is_due)
        .collect();
    if due.is_empty() {
        return Ok(());
    }
    let tokens = readable_tokens(&due);
    if tokens.is_empty() {
        return Ok(());
    }
    let exhausted = exhausted_now(root, now);
    for (fingerprint, token) in tokens {
        if !exhausted.contains(&fingerprint) && requests.admits().is_ok() {
            look_up_one(root, &fingerprint, &token, requests)?;
        }
    }
    Ok(())
}

fn look_up_one(
    root: &Path,
    fingerprint: &TokenId,
    token: &str,
    requests: &mut Requests,
) -> crate::Result<()> {
    let owners = root.join("owners");
    home::ensure_dir(&owners)?;
    // Held across the request, so a report that waited here reads the answer rather than
    // sending a second one.
    let _turn = lock::exclusive_at(&owners.join(format!("{}.lock", fingerprint.as_str())))?;
    let now = OffsetDateTime::now_utc();
    let Ok(before) = standing(root, fingerprint) else {
        return Ok(());
    };
    let Some(sent) = before.due(now) else {
        return Ok(());
    };
    let attempts = sent + 1;
    store(
        root,
        fingerprint,
        State::Pending { account: () },
        attempts,
        now,
    )?;
    let learned = match requests.get(Purpose::Account, "user", Some(token)) {
        Reply::Answered(response) if response.status == Some(200) => {
            match serde_json::from_str::<Account>(&response.body) {
                Ok(account) => State::Known { account },
                // A success naming no account is no answer this build can keep.
                Err(_) => return Ok(()),
            }
        }
        Reply::Answered(_) => State::None { account: () },
        Reply::Unanswered(_) => return Ok(()),
        Reply::NotStarted(_) => return put_back(root, fingerprint, &before),
    };
    store(root, fingerprint, learned, attempts, now)
}

/// Undoes the attempt written for a request that never left: it cost GitHub nothing. No
/// test fails the undoing itself, which takes the directory changing between the write
/// just made and this one; it is the error the write before it is driven to.
fn put_back(root: &Path, fingerprint: &TokenId, before: &Standing) -> crate::Result<()> {
    match before {
        Standing::Pending { attempts, last } => store(
            root,
            fingerprint,
            State::Pending { account: () },
            *attempts,
            *last,
        ),
        _ => {
            let path = file_of(root, fingerprint);
            std::fs::remove_file(&path).map_err(crate::error::at("remove", &path))
        }
    }
}

/// The tokens whose latest charged `core` reading on this machine left nothing and has not
/// reset: a lookup now would be one more refusal.
fn exhausted_now(root: &Path, now: OffsetDateTime) -> BTreeSet<TokenId> {
    let seconds = now.unix_timestamp();
    let mut latest = BTreeMap::new();
    for record in records(root, seconds - HOUR - 60, seconds + HOUR).0 {
        let (Some(credential), Some(reading)) = (record.credential, record.rate_limit) else {
            continue;
        };
        if reading.source == RateLimitSource::Charged && reading.resource == "core" {
            let spent = reading.remaining == 0 && i64::from(reading.reset) > seconds;
            let entry = latest
                .entry(TokenId(credential.fingerprint))
                .or_insert((record.at, spent));
            if record.at >= entry.0 {
                *entry = (record.at, spent);
            }
        }
    }
    latest
        .into_iter()
        .filter(|(_, (_, spent))| *spent)
        .map(|(fingerprint, _)| fingerprint)
        .collect()
}

/// Those of `wanted` whose token this process can read, by fingerprint: the environment's
/// first, and `gh` asked only for what is still missing.
fn readable_tokens(wanted: &BTreeSet<TokenId>) -> BTreeMap<TokenId, String> {
    let mut found = BTreeMap::new();
    let mut keep = |token: String| {
        if let Some(fingerprint) = TokenId::of(&token).filter(|id| wanted.contains(id)) {
            found.insert(fingerprint, token);
        }
        found.len() == wanted.len()
    };
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if std::env::var(name).is_ok_and(&mut keep) {
            return found;
        }
    }
    for account in signed_in_accounts() {
        let mut args = vec!["auth", "token", "--hostname", HOST];
        if let Some(account) = &account {
            args.extend(["--user", account]);
        }
        // Set empty, which `gh` reads as unset: with either set it prints that one back
        // instead of the token it holds.
        let env = [("GH_TOKEN", ""), ("GITHUB_TOKEN", "")];
        let token = gh::attempt_with_env(&args, &env)
            .ok()
            .filter(|answer| answer.code == Some(0))
            .map(|answer| answer.stdout.trim().to_owned());
        if token.is_some_and(&mut keep) {
            break;
        }
    }
    found
}

/// The accounts `gh` is signed in to on github.com, read from its own `hosts.yml`:
/// `gh auth status` would send GitHub a request for each. `None` alone stands for
/// whichever account `gh` answers with, where that file lists none.
///
/// Where no variable places that file, `gh` keeps it under `AppData` on Windows and the
/// home directory elsewhere. Both are read: an account listed in the one `gh` does not use
/// costs a `gh auth token` it answers with nothing, and no request.
fn signed_in_accounts() -> Vec<Option<String>> {
    let directory = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let placed = directory("GH_CONFIG_DIR")
        .or_else(|| directory("XDG_CONFIG_HOME").map(|config| config.join("gh")));
    let places: Vec<PathBuf> = match placed {
        Some(placed) => vec![placed],
        None => directory("AppData")
            .map(|data| data.join("GitHub CLI"))
            .into_iter()
            .chain(home::home_directory().map(|home| home.join(".config").join("gh")))
            .collect(),
    };
    let accounts: BTreeSet<String> = places
        .iter()
        .filter_map(|config| std::fs::read_to_string(config.join("hosts.yml")).ok())
        .filter_map(|text| yaml::from_str::<Value>(&text).ok())
        .filter_map(|hosts| {
            let users = hosts.get(HOST)?.get("users")?.as_object()?;
            Some(users.keys().cloned().collect::<Vec<_>>())
        })
        .flatten()
        .collect();
    if accounts.is_empty() {
        return vec![None];
    }
    accounts.into_iter().map(Some).collect()
}
