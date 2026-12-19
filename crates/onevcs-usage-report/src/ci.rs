//! CI jobs' records, fetched from the workflow artifacts the jobs kept them in.
//!
//! A job's artifact is named for the span of its calls, so a listing alone says which
//! artifacts hold calls of a window, and only those are downloaded. Both are kept under
//! `ci-cache/<owner>/<repo>/`: what has been read once is not asked for again.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use flate2::read::MultiGzDecoder;
use onevcs_usage::Record;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::OffsetDateTime;

use super::answer::job_of;
use super::group::JobInstance;
use super::requests::{Purpose, Requests};
use super::{records, stamp, CiRequest, CiScope, Host, Listings, Response, Unanswered, Unreadable};

const SCHEMA_VERSION: u32 = 1;

/// How a job's artifact is named, before the span of its calls.
const ARTIFACT_PREFIX: &str = "github-usage-";

/// How long before a kept listing was taken its word on an artifact is trusted: this
/// machine's clock may run ahead of the one GitHub stamps artifacts by.
const CLOCK_MARGIN: time::Duration = time::Duration::minutes(5);

/// The furthest page a kept listing may name: more than any repository's artifacts fill.
const LAST_PAGE: u32 = 1_000_000;

/// The most one artifact may hold, as an archive and unpacked, its compressed record files
/// expanded. The busiest job sized for records a few thousand calls of at most 4 KiB.
const UNPACKED_LIMIT: u64 = 64 * 1024 * 1024;

/// The hours a report asks CI about, in epoch seconds, `end` excluded.
#[derive(Debug, Clone, Copy)]
pub(super) struct Hours {
    pub begin: i64,
    pub end: i64,
}

/// Where a report's CI records came from, and what it did not read.
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct CiSources {
    pub repositories: Vec<ListedRepository>,
    pub jobs: Vec<JobRead>,
    pub not_listed: Vec<NotListed>,
    pub not_downloaded: Vec<NotDownloaded>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ListedRepository {
    pub repository: String,
    pub listed_at: Moment,
    /// Whether the listing answered without being taken again.
    pub kept: bool,
}

/// One CI job instance whose records the report read.
#[derive(Debug, Clone, Serialize)]
pub(super) struct JobRead {
    pub repository: String,
    pub artifact: String,
    /// The job its records name; null where none falls near the window.
    pub job: Option<JobInstance>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct NotListed {
    pub repository: String,
    pub because: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct NotDownloaded {
    pub repository: String,
    pub artifact: String,
    pub because: String,
}

/// The epoch seconds a [`Moment`] may be read as, 1970 to 9998: far enough inside what
/// [`OffsetDateTime`] holds that adding an artifact's lifetime, or taking a margin off,
/// cannot overflow.
const MOMENTS: std::ops::Range<i64> = 0..253_370_764_800;

/// A moment as GitHub and the store both write one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Moment(pub OffsetDateTime);

impl Serialize for Moment {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&stamp(self.0))
    }
}

impl<'de> Deserialize<'de> for Moment {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let at = OffsetDateTime::parse(&String::deserialize(from)?, &Rfc3339)
            .map_err(serde::de::Error::custom)?;
        if !MOMENTS.contains(&at.unix_timestamp()) {
            return Err(serde::de::Error::custom("a time outside 1970 to 9998"));
        }
        Ok(Self(at))
    }
}

/// One repository's `github-usage-*` artifacts as last listed: `listing.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Listing {
    schema_version: u32,
    listed_at: Moment,
    /// The creation time back to which the listing is complete.
    complete_from: Moment,
    /// The page to go on from, only where the request ceiling cut the listing short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_page: Option<u32>,
    artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    id: u64,
    name: String,
    created_at: Moment,
    expires_at: Moment,
}

impl Artifact {
    /// When the job's first and last calls were sent, off the artifact's name.
    fn span(&self) -> Option<(i64, i64)> {
        let mut parts = self.name.strip_prefix(ARTIFACT_PREFIX)?.splitn(3, '-');
        let first = parts.next()?.parse().ok()?;
        let last = parts.next()?.parse().ok()?;
        parts
            .next()
            .filter(|job| !job.is_empty() && first <= last)?;
        Some((first, last))
    }
}

/// What one cached artifact's entry says beside its records: `artifact.json`.
#[derive(Debug, Serialize, Deserialize)]
struct CacheEntry {
    schema_version: u32,
    expires_at: Moment,
}

/// One page of GitHub's answer to an artifact listing.
#[derive(Debug, Deserialize)]
struct Page {
    artifacts: Vec<PagedArtifact>,
}

#[derive(Debug, Deserialize)]
struct PagedArtifact {
    id: u64,
    name: String,
    expired: bool,
    created_at: Moment,
    expires_at: Option<Moment>,
}

/// What a fetch read, and what it could not.
pub(super) struct Fetched {
    pub records: Vec<Record>,
    pub sources: CiSources,
    pub unreadable: Unreadable,
    pub statements: Vec<String>,
}

/// The records CI jobs kept of `hours`, those made from `span.0` up to `span.1`.
pub(super) fn fetch<H: Host>(
    host: &H,
    root: &Path,
    asked: &CiRequest<H::Repository>,
    hours: Hours,
    span: (i64, i64),
    requests: &mut Requests<'_, H>,
    now: OffsetDateTime,
) -> Result<Fetched, H::Error> {
    let mut fetched = Fetched {
        records: Vec::new(),
        sources: CiSources::default(),
        unreadable: Unreadable::default(),
        statements: Vec::new(),
    };
    let sources = &mut fetched.sources;
    let repositories = repositories(host, &asked.scope)?;
    if repositories.is_empty() {
        fetched
            .statements
            .push("no GitHub repository is registered on this machine".to_owned());
        return Ok(fetched);
    }

    let mut held = Vec::new();
    for repository in repositories {
        let repository = H::slug(&repository).to_owned();
        let directory = root.join("ci-cache").join(&repository);
        let taken = List {
            host,
            directory: &directory,
            repository: &repository,
            hours,
            listings: asked.listings,
            now,
        }
        .take(requests);
        if let Some(listing) = taken.listing {
            sources.repositories.push(ListedRepository {
                repository: repository.clone(),
                listed_at: listing.listed_at,
                kept: taken.kept,
            });
            held.extend(
                listing
                    .artifacts
                    .into_iter()
                    .filter(|artifact| artifact.expires_at.0 > now)
                    .map(|artifact| (repository.clone(), directory.clone(), artifact)),
            );
        }
        if let Some(because) = taken.incomplete {
            sources.not_listed.push(NotListed {
                repository: repository.clone(),
                because,
            });
        }
    }

    let reaches_back = held
        .iter()
        .filter_map(|(_, _, artifact)| artifact.span())
        .any(|(first, _)| first < hours.end);
    if !reaches_back {
        fetched.statements.push(
            "no unexpired CI artifact found reaches back to this window: GitHub answers for a CI \
             job only while it keeps that job's artifact"
                .to_owned(),
        );
    }

    for (repository, directory, artifact) in held {
        let overlaps = match artifact.span() {
            Some((first, last)) => first < hours.end && last >= hours.begin,
            // Its name places it nowhere, so only its creation can rule it out.
            None => artifact.created_at.0.unix_timestamp() >= hours.begin,
        };
        if !overlaps {
            continue;
        }
        // Held until the records are read: a compaction deletes an entry whose artifact has
        // expired under this same lock, and one can expire as a report runs.
        let turn = artifact
            .span()
            .map(|_| host.turn(&directory.join("listing.lock")));
        let entry = match &turn {
            None => Err("its name does not say when its calls were made".to_owned()),
            Some(turn) => cached(turn, &directory, &repository, &artifact, requests),
        };
        match entry {
            Ok(entry) => {
                let (records, unreadable) = records(&entry, span.0, span.1);
                sources.jobs.push(JobRead {
                    repository: repository.clone(),
                    artifact: artifact.name,
                    job: job_of(&records),
                });
                fetched.records.extend(records);
                fetched.unreadable.add(unreadable);
            }
            Err(because) => sources.not_downloaded.push(NotDownloaded {
                repository: repository.clone(),
                artifact: artifact.name,
                because,
            }),
        }
    }
    Ok(fetched)
}

/// The repositories asked about, each once however it is capitalised.
fn repositories<H: Host>(
    host: &H,
    scope: &CiScope<H::Repository>,
) -> Result<Vec<H::Repository>, H::Error> {
    let named = match scope {
        CiScope::Repositories(named) => named.clone(),
        CiScope::Registered => host.registered()?,
    };
    let mut seen = BTreeSet::new();
    Ok(named
        .into_iter()
        .filter(|repository| seen.insert(H::slug(repository).to_ascii_lowercase()))
        .collect())
}

/// What one repository's listing came to.
struct Taken {
    /// What is known of its artifacts, whether or not the listing is complete.
    listing: Option<Listing>,
    kept: bool,
    /// Why the listing does not reach back past the hours asked about.
    incomplete: Option<String>,
}

/// One repository's listing, brought up to what one question needs.
struct List<'q, H> {
    host: &'q H,
    directory: &'q Path,
    repository: &'q str,
    hours: Hours,
    listings: Listings,
    /// The moment the report answers at, which decides what has expired.
    now: OffsetDateTime,
}

/// A listing being read, newest artifact first.
struct Walk {
    listed_at: Moment,
    complete_from: Option<Moment>,
    page: u32,
    artifacts: BTreeMap<u64, Artifact>,
}

impl<H: Host> List<'_, H> {
    fn path(&self) -> PathBuf {
        self.directory.join("listing.json")
    }

    /// The kept listing. One this build cannot read answers nothing and is listed again,
    /// which replaces it whole.
    fn kept(&self) -> Option<Listing> {
        let text = std::fs::read_to_string(self.path()).ok()?;
        let listing: Listing = serde_json::from_str(&text).ok()?;
        let coherent = listing.schema_version == SCHEMA_VERSION
            && listing.complete_from <= listing.listed_at
            && listing
                .next_page
                .is_none_or(|page| (2..=LAST_PAGE).contains(&page));
        coherent.then_some(listing)
    }

    fn reaches_back(&self, complete_from: Moment) -> bool {
        complete_from.0.unix_timestamp() <= self.hours.begin
    }

    fn take(&self, requests: &mut Requests<'_, H>) -> Taken {
        let turn = self.host.turn(&self.directory.join("listing.lock"));
        let kept = self.kept();
        if let Err(error) = turn {
            return Taken {
                kept: kept.is_some(),
                listing: kept,
                incomplete: Some(error.to_string()),
            };
        }
        let current = kept.as_ref().filter(|kept| {
            self.listings == Listings::Kept && kept.listed_at.0.unix_timestamp() >= self.hours.end
        });
        if current.is_some_and(|kept| self.reaches_back(kept.complete_from)) {
            return Taken {
                listing: kept,
                kept: true,
                incomplete: None,
            };
        }

        let mut walk = Walk {
            listed_at: Moment(OffsetDateTime::now_utc()),
            complete_from: None,
            page: 1,
            artifacts: BTreeMap::new(),
        };
        // Once the walk meets what the kept listing covers it has that listing's word for
        // the rest, and goes on only from where that one stopped.
        let mut joins = kept.as_ref();
        if let Some((resumed, next)) = current.and_then(|kept| Some((kept, kept.next_page?))) {
            walk.listed_at = resumed.listed_at;
            walk.complete_from = Some(resumed.complete_from);
            walk.page = next;
            joins = None;
        }
        let mut read = 0;
        let mut next_page = None;
        let stopped = loop {
            if let Err(because) = requests.admits() {
                next_page = Some(walk.page);
                break Some(because);
            }
            let (artifacts, more) = match self.page(walk.page, requests) {
                Ok(page) => page,
                Err(because) => break Some(because),
            };
            read += 1;
            walk.page += 1;
            let oldest = artifacts.iter().map(|artifact| artifact.created_at).min();
            walk.artifacts.extend(
                artifacts
                    .into_iter()
                    .filter(|artifact| artifact.name.starts_with(ARTIFACT_PREFIX))
                    .map(|artifact| (artifact.id, artifact)),
            );
            let Some(oldest) = oldest.filter(|_| more) else {
                walk.complete_from = Some(Moment(OffsetDateTime::UNIX_EPOCH));
                break None;
            };
            // Another artifact of that same second may be on the next page.
            let complete_from = Moment(oldest.0 + time::Duration::seconds(1));
            walk.complete_from = walk
                .complete_from
                .min(Some(complete_from))
                .or(Some(complete_from));
            if oldest.0.unix_timestamp() < self.hours.begin {
                break None;
            }
            let met = joins.filter(|kept| oldest.0 < kept.listed_at.0 - CLOCK_MARGIN);
            if let Some(kept) = met {
                if self.reaches_back(kept.complete_from) {
                    walk.complete_from = walk.complete_from.min(Some(kept.complete_from));
                    next_page = kept.next_page;
                    break None;
                }
                if let Some(next) = kept.next_page {
                    walk.complete_from = walk.complete_from.min(Some(kept.complete_from));
                    walk.page = walk.page.max(next);
                }
                joins = None;
            }
        };
        let Some(complete_from) = walk.complete_from.filter(|_| read > 0) else {
            return Taken {
                kept: kept.is_some(),
                listing: kept,
                incomplete: stopped,
            };
        };
        let mut artifacts = walk.artifacts;
        for artifact in kept.into_iter().flat_map(|kept| kept.artifacts) {
            artifacts.entry(artifact.id).or_insert(artifact);
        }
        let mut artifacts: Vec<Artifact> = artifacts.into_values().collect();
        artifacts.sort_by_key(|artifact| std::cmp::Reverse((artifact.created_at, artifact.id)));
        let listing = Listing {
            schema_version: SCHEMA_VERSION,
            listed_at: walk.listed_at,
            complete_from,
            next_page,
            artifacts,
        };
        let written = serde_json::to_string(&listing)
            .map_err(|e| H::refusal(format!("cannot write a listing: {e}")))
            .and_then(|text| self.host.replace(&self.path(), &format!("{text}\n")));
        Taken {
            listing: Some(listing),
            kept: false,
            incomplete: stopped.or_else(|| {
                let error = written.err()?;
                Some(format!(
                    "listed, but the listing could not be kept: {error}"
                ))
            }),
        }
    }

    /// One page of the repository's artifacts, and whether another follows.
    fn page(
        &self,
        page: u32,
        requests: &mut Requests<'_, H>,
    ) -> Result<(Vec<Artifact>, bool), String> {
        let repository = self.repository;
        let page = match page {
            1 => String::new(),
            page => format!("&page={page}"),
        };
        let path = format!("repos/{repository}/actions/artifacts?per_page=100{page}");
        let response = requests
            .get(Purpose::Listing, &path, None)
            .map_err(Unanswered::into_reason)?;
        if response.status != 200 {
            return Err(refusal(&response));
        }
        let page: Page = serde_json::from_str(&response.body)
            .map_err(|e| format!("GitHub's listing is not one this build reads: {e}"))?;
        let now = Moment(self.now);
        let artifacts = page
            .artifacts
            .into_iter()
            .map(|artifact| Artifact {
                id: artifact.id,
                name: artifact.name,
                created_at: artifact.created_at,
                // Deleted before its time, or kept with none stated: either way what the
                // listing keeps has to say whether the artifact is still there.
                expires_at: match artifact.expires_at {
                    Some(at) if !artifact.expired => at,
                    Some(at) => at.min(now),
                    None if artifact.expired => now,
                    None => Moment(artifact.created_at.0 + time::Duration::days(90)),
                },
            })
            .collect();
        Ok((artifacts, response.names_a_next_page()))
    }
}

/// What GitHub said in refusing a request.
fn refusal(response: &Response) -> String {
    let message = serde_json::from_str::<serde_json::Value>(&response.body)
        .ok()
        .and_then(|body| Some(body.get("message")?.as_str()?.to_owned()))
        .unwrap_or_default();
    format!("GitHub answered HTTP {}: {message}", response.status)
}

/// The directory one artifact's records are kept in, downloading it where it is not yet
/// there, which takes the repository's `turn`.
fn cached<H: Host>(
    turn: &Result<H::Turn, H::Error>,
    directory: &Path,
    repository: &str,
    artifact: &Artifact,
    requests: &mut Requests<'_, H>,
) -> Result<PathBuf, String> {
    let entry = directory.join(artifact.id.to_string());
    let is_whole = std::fs::read_to_string(entry.join("artifact.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<CacheEntry>(&text).ok())
        .is_some_and(|kept| kept.schema_version == SCHEMA_VERSION);
    if is_whole {
        return Ok(entry);
    }
    if let Err(error) = turn {
        return Err(error.to_string());
    }
    requests.admits()?;
    let path = format!("repos/{repository}/actions/artifacts/{}/zip", artifact.id);
    let archive = requests
        .download(&path, UNPACKED_LIMIT)
        .map_err(Unanswered::into_reason)?;
    let unkept = |error: std::io::Error| format!("it could not be kept: {error}");
    let unpacked = tempfile::Builder::new()
        .prefix(".unpacking-")
        .tempdir_in(directory)
        .map_err(unkept)?;
    unpack(&archive, unpacked.path())?;
    let kept = serde_json::to_string(&CacheEntry {
        schema_version: SCHEMA_VERSION,
        expires_at: artifact.expires_at,
    })
    .map_err(|error| error.to_string())?;
    std::fs::write(unpacked.path().join("artifact.json"), kept + "\n").map_err(unkept)?;
    if entry.exists() {
        std::fs::remove_dir_all(&entry).map_err(unkept)?;
    }
    std::fs::rename(unpacked.path(), &entry).map_err(unkept)?;
    Ok(entry)
}

/// Writes the `records/` tree of `archive` under `into`, and nothing else it holds.
fn unpack(archive: &[u8], into: &Path) -> Result<(), String> {
    let unusable = |reason: String| format!("it is not an archive of usage records: {reason}");
    let mut archive =
        zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| unusable(e.to_string()))?;
    let mut room = UNPACKED_LIMIT;
    let mut unpacked = false;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| unusable(e.to_string()))?;
        let Some((day, hour)) = file.name().ok().and_then(|named| record_file(&named)) else {
            continue;
        };
        let directory = into.join("records").join(day);
        let path = directory.join(&hour);
        let mut contents = Vec::new();
        file.by_ref()
            .take(room + 1)
            .read_to_end(&mut contents)
            .map_err(|e| unusable(e.to_string()))?;
        let expanded = if hour.ends_with(".gz") {
            // One that breaks off is the reader's to report: what matters here is how much
            // it would make that reader hold.
            let expanding = MultiGzDecoder::new(&contents[..]).take(room + 1);
            expanded_length(expanding)
        } else {
            contents.len() as u64
        };
        room = room
            .checked_sub(expanded.max(contents.len() as u64))
            .ok_or_else(|| unusable(format!("it unpacks to over {UNPACKED_LIMIT} bytes")))?;
        std::fs::create_dir_all(&directory)
            .and_then(|()| std::fs::write(&path, &contents))
            .map_err(|e| format!("it could not be kept: {e}"))?;
        unpacked = true;
    }
    if unpacked {
        Ok(())
    } else {
        Err(unusable("it holds no record file".to_owned()))
    }
}

fn expanded_length(mut expanding: impl Read) -> u64 {
    let mut length = 0;
    let mut chunk = [0; 8192];
    while let Ok(read @ 1..) = expanding.read(&mut chunk) {
        length += read as u64;
    }
    length
}

/// The day and file of a path the store's layout names a record file by. An archive comes
/// from a workflow anybody may have changed, so no other path in it is written anywhere.
fn record_file(name: &str) -> Option<(String, String)> {
    let mut parts = name.split('/');
    let (records, day, file) = (parts.next()?, parts.next()?, parts.next()?);
    let is_day = time::Date::parse(day, format_description!("[year]-[month]-[day]")).is_ok();
    let is_hour = |hour: &str| hour.len() == 2 && hour.parse::<u8>().is_ok_and(|hour| hour < 24);
    let is_plain = |late: &str| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
        !late.is_empty() && late.bytes().all(plain)
    };
    let is_records = file.split_once('.').is_some_and(|(hour, kind)| {
        let late = kind
            .strip_prefix("late-")
            .and_then(|late| late.strip_suffix(".jsonl"));
        is_hour(hour) && (kind == "jsonl" || kind == "jsonl.gz" || late.is_some_and(is_plain))
    });
    (records == "records" && parts.next().is_none() && is_day && is_records)
        .then(|| (day.to_owned(), file.to_owned()))
}
