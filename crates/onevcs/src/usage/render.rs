//! A report as a person reads it: the same figures as its JSON, in the same order.

use std::fmt::{self, Formatter};

use serde::Serialize;

use super::answer::{
    Amount, EndpointReading, Figures, OtherWindow, OwnerName, RemainderAnswer, Report, Section,
    Sources, Total, WindowAnswer,
};
use super::group::{JobInstance, Row, Split, Tally, Value};
use super::owner::{Token, TokenId};
use super::requests::REQUEST_CEILING;
use super::Dimension;

/// Where a labelled line's text begins.
const LABEL: usize = 18;

impl fmt::Display for Report {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        writeln!(f, "GitHub usage · window {}\n", self.asked)?;
        sources(f, &self.sources)?;
        for window in &self.windows {
            answered(f, window, &self.sources.machine)?;
        }
        if !self.statements.is_empty() {
            writeln!(f)?;
        }
        for statement in &self.statements {
            writeln!(f, "  {}", inert(statement))?;
        }
        Ok(())
    }
}

fn line(f: &mut Formatter<'_>, label: &str, text: &str) -> fmt::Result {
    writeln!(f, "  {label:<LABEL$}{}", inert(text))
}

/// `text` with every control character escaped. What a workflow, a record or GitHub named
/// can hold any, and one printed as it is could rewrite the terminal or forge a line.
fn inert(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let escaped = c.is_control().then(|| c.escape_default());
            let plain = escaped.is_none().then_some(c);
            escaped.into_iter().flatten().chain(plain)
        })
        .collect()
}

/// `n` with its thousands separated.
fn count(n: impl Into<u128>) -> String {
    let digits = n.into().to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn calls(n: usize) -> String {
    let word = if n == 1 { "call" } else { "calls" };
    format!("{} {word}", count(n as u128))
}

fn amount(of: u64, at_least: bool) -> String {
    let bound = if at_least { "at least " } else { "" };
    format!("{bound}{}", count(of))
}

fn sources(f: &mut Formatter<'_>, sources: &Sources) -> fmt::Result {
    line(
        f,
        "sources",
        &format!("this machine: {} (its own store)", sources.machine),
    )?;
    match &sources.ci {
        None => line(f, "", "CI: not asked for (no --ci)")?,
        Some(ci) => {
            let found = format!(
                "CI: {} repositories listed, {} job artifacts read",
                ci.repositories.len(),
                ci.jobs.len()
            );
            line(f, "", &found)?;
            for listed in &ci.repositories {
                let how = if listed.kept {
                    "kept listing, taken"
                } else {
                    "listed"
                };
                let at = word(&listed.listed_at);
                line(f, "", &format!("  {} · {how} {at}", listed.repository))?;
            }
            for job in &ci.jobs {
                let named = match &job.job {
                    Some(instance) => job_name(instance),
                    None => format!("{} · no record near this window", job.repository),
                };
                line(f, "", &format!("  {named} · artifact {}", job.artifact))?;
            }
            for missed in &ci.not_listed {
                let text = format!(
                    "  {} · not listed to the end: {}",
                    missed.repository, missed.because
                );
                line(f, "", &text)?;
            }
            for missed in &ci.not_downloaded {
                let text = format!(
                    "  {} · not downloaded: {}: {}",
                    missed.repository, missed.artifact, missed.because
                );
                line(f, "", &text)?;
            }
        }
    }
    let sent = sources.requests;
    let text = format!(
        "GitHub requests this report sent: {} ({} account lookups, {} listings, {} downloads; a \
         report stops at {REQUEST_CEILING})",
        sent.sent, sent.account_lookups, sent.listings, sent.downloads
    );
    line(f, "", &text)
}

/// A value whose JSON is one string, as that string.
fn word(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => text,
        _ => String::new(),
    }
}

fn answered(f: &mut Formatter<'_>, window: &WindowAnswer, machine: &str) -> fmt::Result {
    writeln!(f, "\n{}", "═".repeat(88))?;
    let span = format!("{} → {}", window.from, window.to);
    match window.reset {
        Some(reset) => line(f, "window", &format!("{span}, resetting at {reset}"))?,
        None => line(f, "window", &span)?,
    }
    if let Some(at) = &window.exhausted_at {
        line(f, "exhausted", at)?;
    }
    if let Some(nothing) = &window.nothing_recorded {
        writeln!(f)?;
        line(f, "total", "unknown")?;
        line(f, "remainder", "unknown")?;
        writeln!(f, "  {}", nothing.because)?;
    }
    for (at, section) in window.sections.iter().enumerate() {
        if at > 0 {
            writeln!(f, "\n{}", "─".repeat(88))?;
        } else {
            writeln!(f)?;
        }
        owner(f, section, machine)?;
    }
    if !window.other_windows.is_empty() {
        writeln!(f, "\nAlso called in this hour, charged to other windows:")?;
        for other in &window.other_windows {
            writeln!(f, "  {}", inert(&other_window(other)))?;
        }
    }
    Ok(())
}

fn other_window(other: &OtherWindow) -> String {
    let reading = match (other.highest_used, other.limit, &other.read_at) {
        (Some(used), Some(limit), Some(at)) => {
            format!(
                "highest reading {} of {} at {at}",
                count(used),
                count(limit)
            )
        }
        _ => "no reading of its own".to_owned(),
    };
    format!(
        "{} · {} · {} · {reading} · ask --window {}",
        owner_name(&other.owner),
        other.resource,
        calls(other.calls),
        other.reset
    )
}

fn owner_name(owner: &OwnerName) -> String {
    match owner {
        OwnerName::Account { login, .. } => format!("account {login}"),
        OwnerName::Credential {
            token,
            account_unknown,
        } => {
            let unknown = if *account_unknown {
                ", account unknown"
            } else {
                ""
            };
            format!("token {}{unknown}", token_name(token))
        }
        OwnerName::Unidentified => "unidentified: calls whose token could not be read".to_owned(),
    }
}

fn token_name(token: &Token) -> String {
    format!("{} ({})", token.fingerprint.as_str(), token.token_type)
}

fn token_list(tokens: &[Token]) -> String {
    let named: Vec<String> = tokens.iter().map(token_name).collect();
    named.join(", ")
}

fn owner(f: &mut Formatter<'_>, section: &Section, machine: &str) -> fmt::Result {
    line(f, "owner", &owner_name(&section.owner))?;
    if matches!(section.owner, OwnerName::Account { .. }) {
        line(f, "tokens", &token_list(&section.tokens))?;
    }
    let unit = word(&section.unit);
    let mut resource = format!("{}, counted in {unit}", section.resource);
    if let Some(reset) = section.reset {
        resource.push_str(&format!(", {} to its reset at {reset}", section.from));
    }
    line(f, "resource", &resource)?;
    if let Some(at) = &section.exhausted_at {
        line(f, "exhausted", at)?;
    }
    match &section.figures {
        Figures::Known { total: of, .. } => total(f, of)?,
        Figures::Unknown {
            total_unknown_because: because,
            ..
        } => line(f, "total", &format!("unknown: {because}"))?,
    }
    let Amount {
        amount: of,
        at_least,
    } = section.recorded_spend;
    let spent = format!(
        "{} {unit} over {}",
        amount(of, at_least),
        calls(section.answered.tally.calls)
    );
    line(f, "recorded spend", &spent)?;
    match &section.figures {
        Figures::Known { remainder: of, .. } => {
            remainder(f, of, &section.may_be_one_account_with)?;
        }
        Figures::Unknown { .. } => {
            line(f, "remainder", "unknown: there is no total to take it from")?
        }
    }
    if let Some(reading) = &section.rate_limit_endpoint {
        line(f, reading.label, &endpoint(reading))?;
    }
    if section.labels_truncated + section.fields_truncated > 0 {
        let text = format!(
            "{} records with labels cut, {} with fields cut; all counted",
            section.labels_truncated, section.fields_truncated
        );
        line(f, "truncated", &text)?;
    }
    let refused = &section.rate_limited;
    line(
        f,
        "rate limited",
        &format!(
            "{} refused: {} primary, {} secondary, {} naming neither",
            calls(refused.calls),
            count(refused.primary.tally.calls as u128),
            count(refused.secondary.tally.calls as u128),
            count(refused.unspecified.tally.calls as u128),
        ),
    )?;

    writeln!(
        f,
        "\nRecorded calls: {}",
        count(section.answered.tally.calls as u128)
    )?;
    for table in &section.answered.tables {
        dimension_table(f, &table.dimension, &table.rows, machine)?;
    }
    if section.answered.tables.len() > 1 && !is_default(&section.answered) {
        grouped(f, &section.answered, machine)?;
    }
    for (kind, split) in [
        ("primary limit", &refused.primary),
        ("secondary limit", &refused.secondary),
        ("limit not named", &refused.unspecified),
    ] {
        if split.tally.calls == 0 {
            continue;
        }
        let title = format!("Refused for a rate limit, {kind}");
        writeln!(f, "\n{title}: {}", count(split.tally.calls as u128))?;
        match &split.tables[..] {
            [only] => dimension_table(f, &only.dimension, &only.rows, machine)?,
            _ => grouped(f, split, machine)?,
        }
    }
    Ok(())
}

/// Whether the split is the one nobody asked for, whose every combination would be a table
/// as wide as the job names it repeats.
fn is_default(split: &Split) -> bool {
    split
        .tables
        .iter()
        .map(|table| &table.dimension)
        .eq(&Dimension::DEFAULTS)
}

fn total(f: &mut Formatter<'_>, total: &Total) -> fmt::Result {
    let uncertain = if total.uncertain { ", uncertain" } else { "" };
    let text = format!(
        "{} of {} used, read {}{uncertain}",
        count(total.used),
        count(total.limit),
        total.read_at
    );
    line(f, "total", &text)?;
    if total.uncertain {
        line(f, "", "its readings disagree about the reset:")?;
        for sequence in &total.sequences {
            let with: Vec<&str> = sequence.fingerprints.iter().map(TokenId::as_str).collect();
            let text = format!(
                "  resetting at {}: {} used, read {} with {}",
                sequence.reset,
                count(sequence.highest_used),
                sequence.read_at,
                with.join(", ")
            );
            line(f, "", &text)?;
        }
    }
    Ok(())
}

fn remainder(
    f: &mut Formatter<'_>,
    remainder: &RemainderAnswer,
    may_share: &[OwnerName],
) -> fmt::Result {
    let bound = if remainder.at_most { "at most " } else { "" };
    let figure = if remainder.low == remainder.high {
        count(remainder.high)
    } else {
        format!("{} to {}", count(remainder.low), count(remainder.high))
    };
    line(f, "remainder", &format!("{bound}{figure}"))?;
    line(f, "", remainder.is)?;
    if !may_share.is_empty() {
        line(f, "", "may be one account with:")?;
        for other in may_share {
            line(f, "", &format!("  {}", owner_name(other)))?;
        }
    }
    Ok(())
}

fn endpoint(reading: &EndpointReading) -> String {
    format!(
        "{} of {} used, read {}, resetting at {}; sets no total ({} readings)",
        count(reading.used),
        count(reading.limit),
        reading.read_at,
        reading.reset,
        reading.readings
    )
}

fn job_name(job: &JobInstance) -> String {
    let instance = match job.instance.as_str() {
        "" => String::new(),
        instance => format!(" [{instance}]"),
    };
    format!(
        "{} · {} / {}{instance} · run {} attempt {}",
        job.repository, job.workflow, job.job, job.run_id, job.run_attempt
    )
}

fn cell(dimension: &Dimension, value: &Value, machine: &str) -> String {
    match value {
        Value::Text(text) if *dimension == Dimension::Machine && text == machine => {
            format!("{text} (this machine)")
        }
        Value::Text(text) => text.clone(),
        Value::Job(job) => job_name(job),
        Value::Absent => match dimension {
            Dimension::ManagerSession => "no manager session",
            Dimension::Ci => "(not in a CI job)",
            Dimension::Label(_) => "(no label)",
            _ => "(none named)",
        }
        .to_owned(),
    }
}

/// A row's figures: its calls, its share of them, and its spend where a call is not simply
/// one unit.
struct Columns {
    of: usize,
    with_spend: bool,
}

impl Columns {
    fn new(of: usize, rows: &[&Tally]) -> Self {
        let plain = |tally: &&&Tally| !tally.spend_at_least && tally.spend == tally.calls as u64;
        Self {
            of,
            with_spend: rows.iter().filter(plain).count() != rows.len(),
        }
    }

    fn heads(&self) -> Vec<String> {
        let spend = self.with_spend.then_some("SPEND");
        ["CALLS", "SHARE"]
            .into_iter()
            .chain(spend)
            .map(str::to_owned)
            .collect()
    }

    fn cells(&self, tally: &Tally) -> Vec<String> {
        let share = tally.calls as f64 * 100.0 / self.of.max(1) as f64;
        let mut cells = vec![count(tally.calls as u128), format!("{share:.1}%")];
        if self.with_spend {
            cells.push(amount(tally.spend, tally.spend_at_least));
        }
        cells
    }
}

fn dimension_table(
    f: &mut Formatter<'_>,
    dimension: &Dimension,
    rows: &[Row],
    machine: &str,
) -> fmt::Result {
    let tallies: Vec<&Tally> = rows.iter().map(|row| &row.tally).collect();
    let figures = Columns::new(tallies.iter().map(|tally| tally.calls).sum(), &tallies);
    let head = match dimension {
        Dimension::ManagerSession => "MANAGER SESSION / ITS RUNS".to_owned(),
        Dimension::Ci => "CI JOB".to_owned(),
        _ => dimension.to_string().to_uppercase(),
    };
    let mut lines = vec![(vec![head], figures.heads())];
    for row in rows {
        let name = cell(dimension, &row.value, machine);
        lines.push((vec![name], figures.cells(&row.tally)));
        if let Some(session) = &row.session {
            lines.push((
                vec!["  its own calls".to_owned()],
                figures.cells(&session.own),
            ));
            for run in &session.runs {
                lines.push((
                    vec![format!("  run {}", run.run_id)],
                    figures.cells(&run.tally),
                ));
            }
        }
    }
    columns(f, &lines)
}

fn grouped(f: &mut Formatter<'_>, split: &Split, machine: &str) -> fmt::Result {
    let dimensions: Vec<&Dimension> = split.tables.iter().map(|table| &table.dimension).collect();
    let tallies: Vec<&Tally> = split.groups.iter().map(|group| &group.tally).collect();
    let figures = Columns::new(split.tally.calls, &tallies);
    let heads = dimensions
        .iter()
        .map(|dimension| dimension.to_string().to_uppercase())
        .collect();
    let mut lines = vec![(heads, figures.heads())];
    for group in &split.groups {
        let names = dimensions
            .iter()
            .zip(&group.values)
            .map(|(dimension, value)| cell(dimension, value, machine))
            .collect();
        lines.push((names, figures.cells(&group.tally)));
    }
    columns(f, &lines)
}

/// One line of a table: its names, then its figures.
type Line = (Vec<String>, Vec<String>);

/// A table whose names align left and whose figures align right.
fn columns(f: &mut Formatter<'_>, lines: &[Line]) -> fmt::Result {
    let shown = |cells: &[String]| cells.iter().map(|cell| inert(cell)).collect();
    let lines: Vec<Line> = lines
        .iter()
        .map(|(names, figures)| (shown(names), shown(figures)))
        .collect();
    let width = |cells: fn(&Line) -> &Vec<String>, at: usize| {
        lines
            .iter()
            .filter_map(|line| cells(line).get(at))
            .map(|cell| cell.chars().count())
            .max()
            .unwrap_or(0)
    };
    writeln!(f)?;
    for (names, figures) in &lines {
        f.write_str(" ")?;
        for (at, name) in names.iter().enumerate() {
            write!(f, " {name:<0$} ", width(|line| &line.0, at))?;
        }
        for (at, figure) in figures.iter().enumerate() {
            write!(f, " {figure:>0$}", width(|line| &line.1, at))?;
        }
        writeln!(f)?;
    }
    Ok(())
}
