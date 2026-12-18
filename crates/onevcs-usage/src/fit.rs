//! Fitting a record into one line of the store.
//!
//! Every length here is of a value's serialised JSON string in bytes, escapes included
//! and quotes excluded, because that is what the line is made of.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use crate::model::Record;

/// The longest line the store holds, its newline included. A single append of it never
/// interleaves with another process's.
pub(crate) const MAX_LINE: usize = 4096;

const ELLIPSIS: char = '…';
const ROUTE_MAX: usize = 128;
const ROUTE_PART_MAX: usize = 32;

/// `serde_json`'s escaping: a short escape where JSON has one, `\u00XX` for every other
/// control character, and everything else as it is.
fn char_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\u{8}' | '\t' | '\n' | '\u{c}' | '\r' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}

fn serialised_len(text: &str) -> usize {
    text.chars().map(char_len).sum()
}

/// `text` as its longest prefix that fits `max` followed by `…`, or `None` where it
/// already fits.
fn cut(text: &str, max: usize) -> Option<String> {
    if serialised_len(text) <= max {
        return None;
    }
    let mut room = max.saturating_sub(char_len(ELLIPSIS));
    let mut kept: String = text
        .chars()
        .take_while(|c| {
            let fits = char_len(*c) <= room;
            room = room.saturating_sub(char_len(*c));
            fits
        })
        .collect();
    kept.push(ELLIPSIS);
    Some(kept)
}

/// A route over its bound, with each path segment and query key cut to its own bound
/// first, so one long segment does not cost the rest of the route.
fn cut_route(route: &str) -> Option<String> {
    if serialised_len(route) <= ROUTE_MAX {
        return None;
    }
    let cut_parts = |text: &str, separator: &str| {
        text.split(separator)
            .map(|part| cut(part, ROUTE_PART_MAX).unwrap_or_else(|| part.to_owned()))
            .collect::<Vec<_>>()
            .join(separator)
    };
    let parts = match route.split_once('?') {
        Some((path, query)) => format!("{}?{}", cut_parts(path, "/"), cut_parts(query, "&")),
        None => cut_parts(route, "/"),
    };
    Some(cut(&parts, ROUTE_MAX).unwrap_or(parts))
}

/// Cuts every free-form field to its bound, and answers whether any was over it.
pub(crate) fn bound_fields(record: &mut Record) -> bool {
    let mut any = false;
    let mut replace = |field: &mut String, shorter: Option<String>| {
        if let Some(shorter) = shorter {
            *field = shorter;
            any = true;
        }
    };
    let route = cut_route(&record.route);
    replace(&mut record.route, route);

    let mut bounded = vec![
        (&mut record.machine, 64),
        (&mut record.tool, 24),
        (&mut record.tool_version, 24),
        (&mut record.caller, 64),
        (&mut record.method, 10),
    ];
    bounded.extend(record.operation.as_mut().map(|field| (field, 64)));
    bounded.extend(record.repository.as_mut().map(|field| (field, 100)));
    bounded.extend(record.manager_session.as_mut().map(|field| (field, 64)));
    if let Some(credential) = &mut record.credential {
        bounded.push((&mut credential.token_type, 24));
    }
    if let Some(rate_limit) = &mut record.rate_limit {
        bounded.push((&mut rate_limit.resource, 32));
    }
    if let Some(ci) = &mut record.ci {
        bounded.extend([
            (&mut ci.repository, 100),
            (&mut ci.workflow, 64),
            (&mut ci.job, 64),
            (&mut ci.run_id, 20),
            (&mut ci.run_attempt, 10),
            (&mut ci.instance, 32),
            (&mut ci.runner_os, 16),
        ]);
    }
    for (field, max) in bounded {
        let shorter = cut(field, max);
        replace(field, shorter);
    }
    any
}

/// `"key":"value"`.
fn entry_len(key: &str, value: &str) -> usize {
    serialised_len(key) + serialised_len(value) + r#""":"""#.len()
}

/// Shortens `labels` until a line of `without_labels` bytes fits with them in it, and
/// answers how many were removed whole.
///
/// `without_labels` is the line with `"labels":{}`, `"labels_truncated":true` and
/// `"labels_removed":0`.
fn shorten_labels(labels: &mut BTreeMap<String, String>, without_labels: usize) -> u16 {
    let entries: usize = labels.iter().map(|(k, v)| entry_len(k, v)).sum();
    let mut line = without_labels + entries + labels.len().saturating_sub(1);

    let mut longest_first: Vec<(usize, String)> = labels
        .iter()
        .map(|(key, value)| (serialised_len(value), key.clone()))
        .filter(|(len, _)| *len > char_len(ELLIPSIS))
        .collect();
    longest_first.sort_by(|(a, a_key), (b, b_key)| (Reverse(a), a_key).cmp(&(Reverse(b), b_key)));
    let nothing_to_cut = longest_first.is_empty();
    for (position, (len, key)) in longest_first.into_iter().enumerate() {
        // The first value is always cut: the caller's line did not fit, and `true` being a
        // byte shorter than `false` must not by itself make it.
        if line <= MAX_LINE && position > 0 {
            return 0;
        }
        let excess = line.saturating_sub(MAX_LINE).max(1);
        let max = len.saturating_sub(excess).max(char_len(ELLIPSIS));
        // Both always match, so there is no other arm to drive: the key came from this map,
        // and `max` is under `len`, which is over the ellipsis's own length.
        if let Some(value) = labels.get_mut(&key) {
            if let Some(shorter) = cut(value, max) {
                line = line - len + serialised_len(&shorter);
                *value = shorter;
            }
        }
    }

    let mut removed = 0_u16;
    // That same byte must not leave a record saying it was truncated with every label
    // whole, so where no value could be cut one label goes whatever the line's length.
    while line > MAX_LINE || (nothing_to_cut && removed == 0) {
        // Never reached, so not driven: a line is over the limit only for its labels. The
        // suite holds the largest line without any under 1,700 bytes.
        let Some((key, value)) = labels.pop_last() else {
            break;
        };
        line -= entry_len(&key, &value) + usize::from(!labels.is_empty());
        let digits = removed.to_string().len();
        removed = removed.saturating_add(1);
        line += removed.to_string().len() - digits;
    }
    removed
}

/// The line `record` is written as: its free-form fields within their bounds, under
/// `manager_session` and `labels`, in at most [`MAX_LINE`] bytes.
pub(crate) fn line(
    record: &Record,
    manager_session: Option<String>,
    labels: BTreeMap<String, String>,
) -> serde_json::Result<Vec<u8>> {
    let mut fitted = Record {
        manager_session,
        labels,
        labels_truncated: false,
        labels_removed: 0,
        ..record.clone()
    };
    fitted.fields_truncated = bound_fields(&mut fitted);

    let mut line = serde_json::to_vec(&fitted)?;
    if line.len() + 1 > MAX_LINE {
        let mut labels = std::mem::take(&mut fitted.labels);
        fitted.labels_truncated = true;
        let without_labels = serde_json::to_vec(&fitted)?.len() + 1;
        fitted.labels_removed = shorten_labels(&mut labels, without_labels);
        fitted.labels = labels;
        line = serde_json::to_vec(&fitted)?;
    }
    line.push(b'\n');
    Ok(line)
}
