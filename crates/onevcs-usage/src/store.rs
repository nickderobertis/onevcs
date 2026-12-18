//! The local store: one append per record, and the one reader of what was appended.

use std::collections::hash_map::RandomState;
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use flate2::bufread::MultiGzDecoder;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::{Date, OffsetDateTime, UtcOffset};

use crate::error::{Error, Result};
use crate::fit::{self, MAX_LINE};
use crate::model::Record;
use crate::{context, environment, DISABLE_ENV, SCHEMA_VERSION};

const DAY_FORMAT: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");
const HOUR_NANOS: i128 = 3_600_000_000_000;

/// How long after an hour ends its records stop being appended to its file, one hour
/// before compaction may replace that file.
const LATE_AFTER_HOURS: i128 = 47;

/// Writes `record` to this process's store as one line of at most 4096 bytes.
///
/// It is written as given but for what only the moment of writing decides:
/// `manager_session` and `labels` are [`manager_session`](crate::manager_session)'s and
/// [`labels`](crate::labels)' answers, a free-form field longer than its bound is cut, and
/// labels that do not fit in the space left are shortened and then removed, the three
/// truncation fields saying so. A request is never dropped for its size.
///
/// It makes no request, takes no lock and never fails its caller: an error is swallowed,
/// because losing a record must not cost anybody the request it describes.
pub fn record(record: &Record) {
    if std::env::var_os(DISABLE_ENV).is_some_and(|value| value == "1") {
        return;
    }
    let _ = environment::root().map(|root| write(&root, record));
}

fn write(root: &Path, record: &Record) -> io::Result<()> {
    let line = fit::line(record, context::manager_session(), context::labels())?;
    // `fit::line` has already refused a time with no UTC form, and every one that has it
    // formats: neither error below can be reached to be driven. The suite drives that first
    // refusal, which ends this function through the same `?`.
    let at = record
        .at
        .checked_to_offset(UtcOffset::UTC)
        .ok_or_else(|| io::Error::other("the time has no UTC form"))?;
    let day = at.date().format(DAY_FORMAT).map_err(io::Error::other)?;
    let hour = at.hour();
    let directory = root.join("records").join(day);
    std::fs::create_dir_all(&directory)?;

    let hour_end = (at.unix_timestamp_nanos().div_euclid(HOUR_NANOS) + 1) * HOUR_NANOS;
    let since = OffsetDateTime::now_utc().unix_timestamp_nanos() - hour_end;
    if since >= LATE_AFTER_HOURS * HOUR_NANOS {
        return write_late(&directory, hour, &line);
    }
    // One `write`, never `write_all`: a second call could land after another process's. So
    // a line the system takes only part of, as a filling disk does, stays torn, and the
    // next append runs on from it: `read` answers one error for the two, then the rest.
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(directory.join(format!("{hour:02}.jsonl")))?
        .write(&line)
        .map(drop)
}

fn write_late(directory: &Path, hour: u8, line: &[u8]) -> io::Result<()> {
    // `RandomState` is seeded per process and stepped per call, which the pid beside it
    // cannot promise alone: two containers sharing a store can share a pid. No test makes
    // two names meet, which would take guessing that seed: `create_new` refuses the second
    // through the `?` the suite drives with a directory that takes no file.
    let random = RandomState::new().build_hasher().finish();
    let name = format!("{hour:02}.late-{}-{random:016x}", std::process::id());
    let temporary = directory.join(format!(".{name}.tmp"));
    // One left behind by a write that failed is read by nothing and goes with its day.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?
        .write_all(line)?;
    // No test makes this rename alone fail: the name is random and the directory has just
    // taken a file, so it would take a mounted filesystem or a race with an external
    // process. The suite proves the same `?` on the open and the write above, and that a
    // file still under its temporary name is not read.
    std::fs::rename(&temporary, directory.join(format!("{name}.jsonl")))
}

/// Every record under `root` whose `at` is in `from..to` (`to` excluded), each once, hour
/// by hour; an hour's records are in the order they were written, its late ones last.
///
/// `root` is a store's root, or a directory holding a fetched CI artifact's `records/`
/// tree. A store that holds nothing is empty rather than an error. What cannot be read is
/// an `Err` in its place, and reading goes on after it.
pub fn read(
    root: &Path,
    from: OffsetDateTime,
    to: OffsetDateTime,
) -> impl Iterator<Item = Result<Record>> {
    let range = from.unix_timestamp_nanos()..to.unix_timestamp_nanos();
    let files = match files(&root.join("records"), &range) {
        Ok(files) => files,
        Err(error) => vec![Err(error)],
    };
    files
        .into_iter()
        .flat_map(|file| -> Box<dyn Iterator<Item = Result<Record>>> {
            match file.and_then(Lines::open) {
                Ok(Some(lines)) => Box::new(lines),
                Ok(None) => Box::new(std::iter::empty()),
                Err(error) => Box::new(std::iter::once(Err(error))),
            }
        })
        .filter(move |record| match record {
            Ok(record) => range.contains(&record.at.unix_timestamp_nanos()),
            Err(_) => true,
        })
}

/// One file's worth of records.
enum RecordFile {
    /// An hour's, plain or compressed: which is decided when it is opened, because
    /// compaction may replace one with the other while a reader is elsewhere.
    Hour {
        directory: PathBuf,
        hour: u8,
    },
    Late(PathBuf),
}

/// The names in a directory, or none where it is not there: a store nothing was written
/// to, or a day compaction deleted.
///
/// No test makes a listing fail part-way, which would take a faulty mounted filesystem: it
/// answers the same `Err` as a directory that cannot be listed at all, which is driven.
fn names(directory: &Path) -> Result<Vec<String>> {
    let listed = std::fs::read_dir(directory).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.file_name().into_string().unwrap_or_default()))
            .collect::<io::Result<Vec<_>>>()
    });
    match listed {
        Ok(mut names) => {
            names.sort();
            Ok(names)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(source) => Err(Error::Io {
            path: directory.to_owned(),
            source,
        }),
    }
}

fn files(records: &Path, range: &std::ops::Range<i128>) -> Result<Vec<Result<RecordFile>>> {
    let overlaps = |start: i128, length: i128| start < range.end && start + length > range.start;
    let mut files = Vec::new();
    for day in names(records)? {
        let Ok(date) = Date::parse(&day, DAY_FORMAT) else {
            continue;
        };
        let midnight = date.midnight().assume_utc().unix_timestamp_nanos();
        if !overlaps(midnight, 24 * HOUR_NANOS) {
            continue;
        }
        let directory = records.join(&day);
        let names = match names(&directory) {
            Ok(names) => names,
            Err(error) => {
                files.push(Err(error));
                continue;
            }
        };
        for hour in (0..24_u8)
            .filter(|hour| overlaps(midnight + i128::from(*hour) * HOUR_NANOS, HOUR_NANOS))
        {
            files.push(Ok(RecordFile::Hour {
                directory: directory.clone(),
                hour,
            }));
            let prefix = format!("{hour:02}.late-");
            files.extend(
                names
                    .iter()
                    .filter(|name| name.starts_with(&prefix) && name.ends_with(".jsonl"))
                    .map(|name| Ok(RecordFile::Late(directory.join(name)))),
            );
        }
    }
    Ok(files)
}

/// The records of one open file.
struct Lines {
    path: PathBuf,
    /// `None` once the file is spent or stopped answering.
    reader: Option<Box<dyn BufRead>>,
    number: u64,
}

impl Lines {
    /// Opens a file's records, or answers `None` where there are none.
    fn open(file: RecordFile) -> Result<Option<Self>> {
        let candidates = match file {
            // Compressed first, so a leftover plain file is never read; and again last, for
            // an hour compacted between the first two. No test arranges that instant: it is
            // two system calls wide, and holding a reader inside it would take a mounted
            // filesystem. Each open alone is driven by the compressed and plain journeys.
            RecordFile::Hour { directory, hour } => {
                let compressed = directory.join(format!("{hour:02}.jsonl.gz"));
                let plain = directory.join(format!("{hour:02}.jsonl"));
                vec![compressed.clone(), plain, compressed]
            }
            RecordFile::Late(path) => vec![path],
        };
        for path in candidates {
            let reader: Box<dyn BufRead> = match File::open(&path).map(BufReader::new) {
                Ok(file) if path.extension().is_some_and(|extension| extension == "gz") => {
                    Box::new(BufReader::new(MultiGzDecoder::new(file)))
                }
                Ok(file) => Box::new(file),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(source) => return Err(Error::Io { path, source }),
            };
            return Ok(Some(Self {
                path,
                reader: Some(reader),
                number: 0,
            }));
        }
        Ok(None)
    }
}

/// The next line without its newline, or `None` at the end. A line longer than any this
/// crate writes is read to its end and kept only far enough to show that it is.
fn next_line(reader: &mut dyn BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut started = false;
    loop {
        let buffered = reader.fill_buf()?;
        if buffered.is_empty() {
            return Ok(started.then_some(line));
        }
        started = true;
        let newline = buffered.iter().position(|byte| *byte == b'\n');
        let content = &buffered[..newline.unwrap_or(buffered.len())];
        let room = MAX_LINE.saturating_sub(line.len());
        line.extend(content.iter().take(room));
        let consumed = content.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(Some(line));
        }
    }
}

fn parse(line: &[u8]) -> std::result::Result<Record, String> {
    if line.len() >= MAX_LINE {
        return Err(format!("it is longer than {MAX_LINE} bytes"));
    }
    // The version alone first: a later shape may not parse as this one, and the number is
    // the more useful thing to be told.
    #[derive(serde::Deserialize)]
    struct Versioned {
        schema_version: u32,
    }
    let versioned: Versioned = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    if versioned.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "its schema_version is {}, and this build reads {SCHEMA_VERSION}",
            versioned.schema_version
        ));
    }
    let record: Record = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    if fit::bound_fields(&mut record.clone()) {
        return Err("a field is longer than its bound".to_owned());
    }
    if !record.labels.iter().all(|(k, v)| context::is_label(k, v)) {
        return Err("a label is not of the shape labels have".to_owned());
    }
    Ok(record)
}

impl Iterator for Lines {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        match next_line(self.reader.as_mut()?) {
            Ok(Some(line)) => {
                self.number += 1;
                Some(parse(&line).map_err(|reason| Error::Malformed {
                    path: self.path.clone(),
                    line: self.number,
                    reason,
                }))
            }
            Ok(None) => {
                self.reader = None;
                None
            }
            Err(source) => {
                self.reader = None;
                Some(Err(Error::Io {
                    path: self.path.clone(),
                    source,
                }))
            }
        }
    }
}
