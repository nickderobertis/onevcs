# The onevcs contract

<!--
Everything below the horizontal rule is the approved contract, committed
verbatim. It is the source of truth for the crate's public surface, and the
suite reads its fixtures out of this file — the JSON envelope, the rules YAML,
the Rust declarations, the CLI usage, and the event-kind list are all extracted
and asserted against the code, so editing one without the other fails the gate.

Do not reword, reformat, or "fix" the text below. A conflict inside it is
reported, not resolved by editing.

Scope note: the task that approved this also carried a packaging section naming a
host-local reference checkout. That section governs how this repository is built
and released rather than what the crate exposes, so it is not reproduced here.
-->

## Amendments, recorded outside the approved text

### A completed check may still have no verdict, and a missed release may be acknowledged

A required check whose conclusion is `cancelled` or `stale` has no verdict. Publication
keeps reading checks for a later run under the same name. A later green conclusion proceeds,
a later red conclusion refuses as `checks-failed`, and reaching the existing bound reports
`checks-unsettled`, naming the check and its no-verdict conclusion. Every other completed
conclusion that is not green remains red. This adds no `FailureKind`. *(Superseded in part
by the draft-lifecycle amendment below: `skipped` is no longer green, and is not red either
— it is a state of its own, `CheckState::Skipped`, which the publication watch reads by its
own rule.)*

`onevcs release acknowledge <REFERENCE> --target <NAME> --version <VERSION>
[--supersede] [--json]` also accepts an automated target when that landing's baseline
for the target is absent or `Unestablished`. It records the version a person states carries
the landing. An established probed baseline still refuses the acknowledgement and names the
probe. Status then answers `Released` with `source: acknowledged`; a probe-derived answer carries
`source: probed`, and the human rendering says `acknowledged` or `probed`. Superseding and
event emission are the same for either target style. This uses the existing acknowledgement
record, so the persisted release-record schema remains version 1.

### The envelope's shape is `onemessagebus`'s, and the words in it are this crate's

The planner ruled that this crate adopts `onemessagebus` 0.4.0 and
`onemessagebus-agent` 0.4.0 in place of its own copy of the shared envelope, and
later that the agent profile crate is retired and each producer declares its own
vocabulary over the bus core. That is the one edit made below the rule: the title
and first sentence of the envelope section now say the *shape* is `onemessagebus`'s
and the words are this crate's, and that `onemessagebus`'s `docs/contract.md` is the
one source of the fenced text, which stays as a copy. Its fixtures are still
extracted by `tests/contract.rs` and parsed through the declared types.

`Envelope`, `EventFilter` and `EventMatcher` are the bus core's generic `Envelope`,
`Filter` and `Matcher` over this crate's own `Vocabulary` implementation, at the
paths they always had; `Phase`, `Dimensions`, `Labels` and `MatchFields` are this
crate's declarations (`crates/onevcs/src/vocabulary.rs`), and `Source` and
`ArtifactRef` are the bus core's. Writing a stream is the bus's `Emitter` over that
vocabulary, splitting one into records is its `Reader`, and a payload's bound and
redaction are its `bound_payload` and `Redactor`. What stays this crate's besides
the vocabulary is `EventKind` (written into the envelope's open `kind`), the phase
each of those kinds belongs to, where a stream and an artifact live, and what its
readers refuse. The bytes a stream carries are unchanged, and
`crates/onevcs/tests/recorded/onevcs-session.ndjson` — a stream a real publication
wrote before the move — is read back and re-serialized byte for byte to prove it.

`Source` is the bus core's **open** newtype rather than the closed three-word enum
the profile crate declared, and this crate's word is `SOURCE_WORD` (`"vcs"`). The
one place a source word arrives from outside is a filter, and a consumer merging
several producers writes one filter for all of them — so a word this crate does not
produce is admitted and matches no envelope of this crate's, where it used to be
refused as an unknown variant. Everything else about a filter is judged exactly as
before: the same kinds, the same phases, the same labels, and the same refusal for a
phase the session does not have.

One refusal 0.23.0 made is not made at 0.4.0, and is a bus-side follow-up rather
than something this crate restores: a filter spec whose `include:` or `exclude:`
names no value is read as the empty list, so it admits everything, where 0.23.0
refused it as a list that was not one. Parsing a filter is the bus's, and
`tests/contract.rs` asserts what 0.4.0 does so the assertion fails the day it
refuses. Every other spec 0.23.0 refused is still refused, in the bus's words.

Four things are decided against the released 0.4.0 rather than taken from it:

- `ArtifactId` stays this crate's own transparent newtype. The bus carries an
  artifact's id as a plain string on `ArtifactRef`, and `RemoteHost::check_log`
  answers a typed one, so the id is wrapped where it crosses that seam.
- `Phase::of` is the `PhaseOf` trait, implemented for `Phase`. `Phase` is the
  profile's type, so an inherent method cannot be added to it here; with the trait
  in scope the call is still spelled `Phase::of(kind)`.
- Every stream numbers its events from the file under the file's own lock, a session
  stream included. A session's stream is written by one process after another, and
  each continues the series the last one left.
- The minimum supported Rust is 1.89, which the bus requires.

Three behaviours are the bus's contract and therefore this crate's:

- Redaction reaches every string in a payload, however deeply nested, where this
  crate once redacted only its top-level text fields. An artifact is redacted by the
  same tables.
- A writer that finds a stream ending in a line no newline finished truncates that
  torn tail before it appends. A reader hands a final line back only once its newline
  is written, so it treats a torn tail as a record still being written rather than a
  line to refuse.
- An envelope is read strictly by its declared keys. An undeclared top-level key is
  refused by name, and absent `labels`, `payload` or `artifacts` read as empty. A
  `kind` is any string on the wire, and a kind `EventKind` does not name is passed over
  by this crate's readers, as it was. A line with no `phase` reads at the phase its
  kind decides.

The contract below is committed verbatim and is never edited. An approved
extension to it is written here instead, and the suite reconciles it with the code
the same way it reconciles the text below.

**The provenance trailer prefix is configurable, and the rules file is at
version 2.** The contract requires `Recovered-Incomplete` trailers and an
incomplete-step commit but fixes no keys, so this crate spells them
`<prefix>Status: incomplete`, `<prefix>Change-Base:`,
`<prefix>Recovered-Incomplete:`, `<prefix>Change-Url:`, and
`<prefix>Landed-Commit:`.

The last records a landing, and it is written on whichever side of one would
otherwise keep no record. A `local-direct` publication squashes a branch onto its
base and opens no change request for anything to find later, so the commit it lands
carries that key on the *base*, with the branch commit whose work it landed as its
value. A change the host lands on its own clock is the mirror of that: the host
writes the change request's own number onto the base, and nothing at all onto the
branch — so the key is written on the *branch* instead, carrying the commit the
change reached its base at (below). One key for both, because both answer the one
question, and a reader tells them apart by which side the commit sits on. A commit
rather than a branch name, because a branch name is spent and re-cut and a landing
of the work that used to wear it must not answer for work that wears it now.

The prefix is the rules file's optional `trailer_prefix` key, unset `Onevcs-`.

Version 2 is that key and nothing else, so the version below is the whole schema
otherwise. A `version: 1` file still loads and still means the default prefix —
there is no field to migrate, only one that is absent — and a `version: 1` file
that *names* a `trailer_prefix` is refused rather than obeyed or ignored: a file
whose key is not in the version it declares reads one way here and another wherever
that version is trusted, and for this key those two readings are provenance written
under one prefix and searched for under another. Version 2 in full:

```yaml
version: 2
trailer_prefix: Onevcs-
rules:
  - match: {host: github.com, owner: acme-corp, name: "*"}
    publication: change-open          # local-direct | change-open | change-auto | change-direct
    approvals: required               # required | none
    gate: {kind: checks}              # checks | pre-push | command: [...]
  - match: {path: "~/projects/*"}
    publication: local-direct
    gate: {kind: pre-push}
default: {publication: change-open, approvals: required, gate: {kind: checks}}
```

`trailer_prefix` is omitted when it is unset, so a version 2 file that configures
nothing is byte-for-byte the version 1 file the contract spells below, with one
number changed.

That default is the value this crate has always written, so a host that configures
nothing sees no change. One prefix is used for writing *and* reading, so a branch
preserved under a prefix is recognized, listed by `recoverable`, and published by
`recover` under that same prefix. A prefix that could not spell a git trailer key
— anything outside letters, digits and `-`, one that does not start with a letter
or a digit, or an empty one — is refused when the rules file is loaded, naming what
was wrong. The key's type is `rules::TrailerPrefix`, which is the one public item
this amendment adds: the check is in its conversion, so an unusable prefix does not
deserialize rather than being caught somewhere later.

A branch whose incomplete marker is written under a prefix this host is *not*
configured with is reported and refused rather than read as complete: `recoverable`
lists it as an incomplete step naming the prefix it found, `integrate` skips it, and
`recover` refuses it and says which prefix to configure. Nothing here knows any
particular prefix — the shape recognized is the marker's own, under whatever prefix
it carries.

**Publishing, closing a session, and reading its events are library calls, and the
session record is behind the seam.** The contract declares the two interfaces "with
a trait seam" and gives a run one answer: a process exit code. A caller embedding
this crate has to branch on what a publication *did*, and neither a `u8` nor the
prose printed beside it carries that — so the first consumer parsed the prose,
wrongly, and shipped it. The root cause is one thing: the session record was
written by `Git` directly rather than through the interface, so a session a
supplied implementation opened was refused by every command that took one.

`Vcs` therefore gains three methods, and each of the operations they serve gains a
typed entry point beside the CLI. The CLI is unchanged — same arguments, same
output, same exit codes — and `run` and `run_with` keep their signatures.

```rust
pub trait Vcs {                              // the five above, unchanged, plus:
    fn session(&self, token: &SessionToken) -> Result<SessionRecord>;
    fn close_session(&self, token: &SessionToken) -> Result<Session>;
    fn publish(&self, token: &SessionToken, req: &PublishRequest, hosting: &dyn Hosting)
        -> Result<Publication>;
}
pub fn publish(p: &Providers, token: &SessionToken, req: &PublishRequest) -> Result<Publication>;
pub fn close_session(p: &Providers, token: &SessionToken) -> Result<Session>;
pub fn session(p: &Providers, token: &SessionToken) -> Result<SessionRecord>;

pub struct SessionRecord { pub session: Session, pub identity: String,
                           pub lifecycle: Lifecycle, pub provenance: Provenance }
pub enum Lifecycle { Open, Closed }
pub struct PublishRequest { pub policy: Option<MergePolicy>, pub title: Option<Subject>,
                            pub body: Option<String> }   // widened by the body amendment
pub struct Subject(String);                  // TryFrom<String>: a title that can be one
pub struct Publication { pub session: SessionToken, pub branch: String,
                         pub policy: MergePolicy, pub outcome: PublishOutcome }
pub enum PublishOutcome {                    // widened by the draft, draft-lifecycle and landings amendments
    Merged(Sha), ChangeOpen(Url), ChangeDraft(Url), ChangeReviewDraft(Url), ChangeReviewDraftUnchecked(Url), Queued(Url), NothingToPublish,
    Failed { kind: FailureKind, reason: String, retained: Option<Retention> },
}
pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented }  // 1 | 2 | 3 | 70
pub enum Retention { HandedBack(PathBuf), Refused(PathBuf) }

impl EventStream {                           // `onevcs events TOKEN`, as values
    pub fn open(session: &SessionToken) -> Result<Self>;
    pub fn session(&self) -> &SessionToken;
    pub fn read(&mut self) -> Result<Vec<Envelope>>;
}
```

`publish` takes the host side explicitly because a publication is the one operation
that reaches both interfaces: the repository side lands it, and the host side opens
and merges the change request. `Providers` still bundles the two, which is what the
free function above takes.

A publication that did not land is a `Failed` outcome rather than an `Err`, exactly
where the CLI reported a non-zero exit rather than a refusal — so the two surfaces
cannot disagree about which failures are which. The exit codes the contract fixes
are unchanged and are now stated once, on `FailureKind::exit_code`, beside
`FailureKind::of(&Error)`, which is how any implementation answers with the kind
this one would.

Three rules that belong to publication rather than to any one implementation of it
are public for the same reason, so a supplied `Vcs` applies the rule rather than a
restatement that could accept what the real one refuses: `MergePolicy::narrow` (a
per-run policy may narrow the repository's and never widen it), `FailureKind::of`,
and `Subject`, which is the type of an explicit title. That one is a *type* rather
than a method because of where a publication would otherwise meet it: it commits
the session's work and merges its base before it composes a message, so a title
refused where the message is composed is refused after a commit nobody can undo.
The check is in the conversion, as it is for every other validated name here, so a
`PublishRequest` carrying a title that could not be a subject is unrepresentable.

**A change request's checks say which of the host's sources they were read from.**
The contract has `change_checks` answer `Vec<Check>`, and this crate read that list
out of `gh pr view --json statusCheckRollup` and `gh pr checks` — and reads it now out of
GitHub's REST check runs and commit statuses on the change request's head, which need the
same permission. **A fine-grained personal access token cannot read either, on any
repository, with any permission**:
GitHub offers no `Checks` permission for that credential class — it existed briefly,
was withdrawn, and has not returned — so both commands answer `Resource not
accessible by personal access token`, and the two methods a lifecycle decides a
merge by were unusable for the credential GitHub steers people toward. The Actions
API is what such a token *can* read, with `Actions: Read`, and a workflow job is the
same unit GitHub posts a check run for.

Reading a narrower source is not free, and the loss is in the answer rather than in
a comment: a check that ran no workflow — anything a third-party integration posted
as a check run or a commit status — is invisible to that credential, and a caller
deciding whether a change may merge has to be able to tell that from having seen
everything. So the return says where it looked.

```rust
pub trait RemoteHost {                       // the six above, one of them widened:
    fn change_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks>;
}
pub struct ChangeChecks { pub checks: Vec<Check>, pub sources: BTreeSet<CheckSource> }
impl ChangeChecks { pub fn complete(&self) -> bool; }        // sources holds StatusChecks
pub enum CheckSource { StatusChecks, Actions, BranchRules }  // status-checks|actions|branch-rules
```

`Check` is unchanged, and so is every other method. `sources` is never empty: a host
whose sources could none of them be read is an `Err` naming each refusal and the
permission that answers one of them, never an empty list — "could not look" reported
as "nothing blocks this" is the one answer that turns an ungated merge into one that
looks gated.

The three sources: `StatusChecks` is the host's own rollup, which is every check on
the change request and carries whether each blocks; `Actions` is the jobs of the
workflow runs on the head commit; `BranchRules` is the repository's rulesets, read
for which checks block a merge into the base when the rollup cannot be. `BranchRules`
is narrower than the rollup's own answer — it reports rulesets and not classic branch
protection — so a repository protected the classic way reports nothing blocking, and
the publication path fails closed on that, waiting for a required check that never
arrives rather than merging without one.

`GitHub` consults the rollup first and falls back to Actions **only** where the
credential may never read the rollup; a rollup that came back garbled, or a host that
would not say which of its checks block, is still a refusal, because answering from
Actions alone whenever the complete answer went wrong would silently drop whatever a
third-party integration posted. `ONEVCS_CHECK_SOURCE` (`auto`, `status-checks`,
`actions`) narrows that to one source for an operator who already knows what their
credential can read; an unrecognized value is refused where it is named.

**A check says which commit the host attached it to, and where it is on the host.**
A change request outlives every commit that is ever its head: each push gives it a
new one, and the host attaches that head's checks seconds to minutes later. Until it
does, the change request still reports the *previous* head's — so a publication
reading "the checks on this change request" moments after pushing read a verdict
about work it had already replaced, and nothing in the answer could tell it. One
did: it declared a required check failed one second before that check had started on
the commit it had just pushed, and spent the work's last retry on it.

```rust
pub struct Check {                       // the four the contract fixed, and two more:
    pub head: Option<Sha>,               // the commit the host attached this check to
    pub url: Option<Url>,                // where the check is on the host
}
```

Two fields and no method over them. What to *do* about a check whose commit is not
the one you are holding is the reading of whoever is holding it — this crate's own
is private to the publication path — so the surface says what the host answered and
stops there.

Both are optional because the answer is the host's to give, and `None` means the
host did not say rather than a commit inferred from the change request's own head:
"nothing has been reported about this commit" and "this check is about the commit
you are holding" are different answers and only one may be acted on. A check naming
no commit is consulted exactly as it was before the field existed — a host that will
not say is not a reason to stall a publication for ever — and a check naming some
other commit is not consulted at all. Both fields are omitted when absent, so a
`Check` an older build serialized still reads.

`GitHub` fills them from its own response rather than from the question it asked.
The checks are read as the change request's head first (`GET .../pulls/{number}`), then
the check runs and commit statuses on that commit, because which head they are about is
the whole of what makes the answer addressable; each check run names its own `head_sha`,
which is the commit it carries, and its `details_url` is the address. The Actions source asks the same field for the change request's head as it
stands *now* rather than as the caller found it, and takes each job's commit from
its workflow run's own `head_sha` and its address from the job's `html_url` — so
both sources answer about the head the host currently has rather than the one it had
when the change request was found.

A publication watches **the commit it pushed** — read from the tree it pushed, not
from the head the host reports, which is the same value only once the host has
noticed — and consults only the checks attached to it or to no commit at all. A
change whose every check names another commit is *pending*: the watch goes on
waiting, and the bound that eventually ends it names the commit nothing has been
reported on. Reported as "no checks", that state is indistinguishable from a change
nothing blocks, which is the same empty list and the opposite answer.

The refusal a red required check produces carries what refused it, beside the
bounded log excerpt it already quoted: the check's URL on the host, and the id of
the artifact this crate had already stored that log as, with the command that prints
it. Whatever is dispatched next reads the refusal rather than the stream, and handed
the word `checks-failed` alone it has to rediscover both.

**Enumerating a repository's session holders is a library call too.** The contract
gives the enumeration one surface — `onevcs session holders REPO [--json]` — and a
caller embedding this crate had no route to it at all: the records, the view over
them, and the reader were each private, so the only way to ask which sessions hold a
repository's workspaces was to spawn the binary and parse what it printed. That is
the same defect the amendment above closed for publishing, met one question earlier:
before a caller has a token to publish or close, it has to find out who is here.

```rust
pub fn session_holders(repo: &str) -> Result<Vec<SessionHolder>>;

pub struct SessionHolder { pub token: SessionToken, pub identity: String,
                           pub branch: String, pub worktree: PathBuf,
                           pub owner_pid: u32, pub state: Lifecycle,
                           pub liveness: Liveness }
pub enum Liveness { Live, Stale }            // live|stale
impl Liveness { pub fn as_str(&self) -> &'static str; }
```

The CLI is a rendering of that call and no longer a second reader of the store, so
its output — the JSON keys, the human line, the exit codes, the refusal of a
repository nothing resolves — is unchanged. `state` rather than `lifecycle` is the
field name for exactly that reason: it is the key the command has always printed,
and the Rust field and the JSON one stay the same word.

`liveness` is reported rather than derived, because a caller cannot derive it: a pid
alone is not an owner, since the OS reuses pids and a later process wearing a dead
session's number would read as live. The answer is that pid *and* the recorded
creation identity of the process behind it, which only the reader of the record has.

It takes no `Providers`, and that is the boundary of what this amendment claims. The
holders are the records under this host's state root — the thing `Git` writes and
the command reads — so there is nothing here for a supplied implementation to
answer, and a `Vcs` that keeps its sessions elsewhere does not appear in the list.
That is the command's own limit, unchanged; routing enumeration through the seam
would add a required method to a trait consumers implement, and is the next
question rather than this one.

<!-- llmlint: ignore[contracts_have_one_source_or_a_drift_gate] this block is a copy
whose source is named and whose drift gate is in this repository. The grammar's one
source is `onemessagebus`'s docs/contract.md, as the envelope section below the rule now
says, and this crate's filter *is* that crate's type, re-exported. What keeps the copy
honest is `a_filter_round_trips_through_the_grammar_and_writes_only_what_was_set` and
`the_amendment_declares_the_filter_a_stream_is_read_through` in tests/contract.rs, which
parse the fixture below — extracted, never restated — through the re-exported type, so a
bus that stopped reading this text fails here. The copy stays because this document is
what this crate's consumers read, and the suite reads its fixtures out of it. -->

**Reading a session's events takes a filter, and it is the grammar the three
producing libraries share.** The contract gives both surfaces one answer: every
event the session wrote. Consumers read the same stream under different attention
budgets — a monitor wants the activity, a planner wants the decisions and the
settlements — and the composition layer (`onepipeline`) that narrowed it for them
would be re-implementing, once per source, the only thing a source can do that a
consumer cannot: not send the event at all. So filtering is owned by each stream
source, and the grammar is the approved one, identical in `onevcs`,
`oneagentgraph`, and `onepipeline`:

```yaml
include:            # list of matchers; absent or empty = everything passes include
  - {source: vcs, kind: "gate-*"}
exclude:            # list of matchers; a match here always rejects (wins over include)
  - {kind: lock-wait}
```

The grammar has one source, the way the envelope's shape does: `onemessagebus`'s
`docs/contract.md`, whose filter type this crate instantiates over its own
vocabulary. This repository keeps the fixture above as a copy of that text and its
suite parses the copy through the declared type, so the grammar and the code that
reads it cannot come apart here without failing. A departure from the grammar is
raised with the bus's owner as a proposal, never taken here.

An envelope passes when it matches any `include` matcher — or `include` is absent
or empty — and matches no `exclude` matcher. Matcher fields are all optional and
conjoin within one matcher: `source` is the envelope's source family, by exact
equality; `kind` is a glob over the event kind's kebab-case wire string, so
`change-*` is `change-opened`, `change-check`, and `change-merged`; and `run_id`,
`node`, `step`, `member`, `persona`, and `significance` are exact equality against the envelope's
reserved `labels` keys, where a matcher naming a label the envelope did not stamp
does not match it. The significance amendment below adds its reader-only legacy
default. A `source` word this crate does not produce is admitted and
matches none of its envelopes, because `Source` is the bus core's open newtype.
Deliberately **not** in the grammar: `stream`, which is a producing process's id
rather than a family, and payload fields, which differ per kind. The filter types
are the bus core's generic ones over this crate's vocabulary, as the envelope is,
and this crate exports them under the names below.

```rust
impl EventStream {                           // `open`, `session`, `read` unchanged, plus:
    pub fn open_filtered(session: &SessionToken, filter: EventFilter) -> Result<Self>;
}
// `pub type EventFilter = onemessagebus::Filter<VcsEvents>;` and
// `pub type EventMatcher = onemessagebus::Matcher<VcsEvents>;`, the bus's `Filter`
// and `Matcher` over this crate's own `Vocabulary` implementation:
pub struct EventFilter { pub include: Vec<EventMatcher>, pub exclude: Vec<EventMatcher> }
pub struct EventMatcher { pub source: Option<Source>, pub kind: Option<String>,
                          pub fields: MatchFields }
pub struct MatchFields { pub significance: Option<Significance>, pub phase: Option<Phase>, pub run_id: Option<String>,
                         pub node: Option<String>, pub step: Option<String>,
                         pub member: Option<String>, pub persona: Option<String> }
impl EventFilter {
    pub fn parse(spec: &str) -> Result<Self, FilterError>;  // the JSON or YAML above
    pub fn matches(&self, envelope: &Envelope) -> bool;
}
```

The command gains the same filter as an argument: `onevcs events TOKEN [--follow]
[--filter SPEC]`, where SPEC is the spec inline as JSON when it opens with `{` and
the path of a file holding one otherwise — decided by the text, so what an
invocation means does not change with the directory it is run from. It applies
identically to a followed read and a one-shot one, and the events it admits are
printed as the bytes the producer wrote rather than as a re-serialization, so a
filtered stream is a subset of the unfiltered one byte for byte.

Additive throughout: `open` is `open_filtered` with `EventFilter::default()`, which
admits everything, and a command with no `--filter` reads exactly what it read
before. A spec that names a field the grammar does not have, a matcher that is not
a mapping, or an `include`/`exclude` that is not a list is refused where the spec is
read, naming the matcher — never read leniently as match-nothing or
match-everything, for the reason the rules loader refuses an unusable bound: both
of those are answers a consumer acts on without ever being told it asked for
something else. Under `--filter` the command reads every line as a value, and is
therefore held to what a reader of values is held to: a line this build cannot
parse, and a line carrying an event of another stream, are both refused where they
are read, naming the line — the same two refusals `EventStream::read` gives,
through the same seam. Unfiltered the command reads nothing and prints the line as
the file's own bytes, which is unchanged. The reason the filtered path cannot keep
that posture is what a filter would otherwise do with such a line: judge one
session's event against a statement its consumer made about another, and then
report it as this session's or drop it in silence. Both are answers about an event
nobody read.

**The grammar carries no version, and this crate does not give it one.** Every
other serialized shape here is versioned — the envelope at `v: 1`, the rules file
at 2, the registry at 5 — and each of those is written and read by this repository
alone, so this repository can bump it. A filter is not: it is written by whoever
configures a run and read by all three libraries, so a `version` key one of them
writes and the others refuse is the shared grammar ceasing to be shared, and the
failure lands on the consumer that did nothing wrong. Adding one here would be
exactly the unilateral change the grammar is fixed against.

So the constraint is stated rather than closed, and what makes an unversioned
document safe is the refusal above: an unknown top-level key — `version` included —
is refused rather than ignored, so a spec written for a grammar this build does not
have fails closed at the boundary instead of being half-read as a narrower filter
than its author wrote. `a_filter_round_trips_through_the_grammar_and_writes_only_what_was_set`
in `tests/contract.rs` holds both halves: nothing this crate writes carries a
version, and a document that names one is refused. Versioning the grammar is a
**proposal to raise with the contract owner across the three repositories** — it
needs one spelling, one meaning for an absent version, and one answer for what an
older build does with a newer document — and until then, the compatible way to
extend a filter is a new matcher field agreed in the same place, which an older
build already refuses rather than misreads.

Two things this crate cannot compile exactly as the grammar is written, recorded
here rather than resolved:

- **`onevcs events` has one output mode, so "both output modes" is one.** The
  command renders NDJSON and nothing else — this crate has no text rendering of an
  event stream to keep in step, unlike `session holders` and `recoverable`, which
  are `--json`-or-human. The filter therefore applies to the one rendering there
  is; a text rendering added later renders the same filtered events, which is the
  shared envelope contract's own rule.
- **`onevcs` stamps none of the reserved label keys today.** It stamps `session`
  and `identity`, which are free-form extras, so a `run_id`, `node`, `step`,
  `member`, or `persona` matcher admits no envelope this crate currently produces —
  correctly, by the grammar's own "a matcher naming a label the envelope did not
  stamp does not match it". The keys are in the matcher because the envelope is
  shared and enrichers stamp them; making `onevcs` stamp them is a question about
  what a session knows of the run around it, not about filtering, and is not
  answered here.

**A change request opens with the body its caller passed, or with none at all.**
The contract gives `ChangeSpec` a `body` and says nothing about where one comes
from, so this crate composed one: every change request it opened carried the
branch's own subject echoed back under `## What`, `Published by onevcs.` under
`## Why`, and an `## Additional info` section holding the publication's provenance
trailers. A reviewer who opened one learned nothing the title had not already told
them, and the layer that does know what the change is *for* — the agent or the
pipeline that asked for the publication — had no way to say it. This crate is the
layer that decides what body a change request gets, so it is the layer that accepts
one.

`PublishRequest` therefore carries the body, declared with the amendment above, and
a publication opens its change request with exactly that text or with no body
whatsoever. Nothing is composed, nothing is appended, and an absent body is absent
rather than empty scaffolding. The provenance trailers do not move: they are the
publication *commit*'s, composed by `compose_message`, and a recovered incomplete
step still records `Recovered-Incomplete:` there — they simply stop appearing in a
change request's body, which was never a record anything read them back out of.

**A publication observes every surface it can fail at, says which failure it was,
and does not settle while the host still has the change.** The contract gives
`publish` one code for a verification failure and one line of prose beside it. Both
were doing too much work. A publication can fail at four surfaces — the gate, the
publishing push, the sync with its base, and the host's required checks — and three
of them threw their evidence away: a rejected push preserved what the hook wrote
only where the resolved policy named `gate: {kind: pre-push}`, which on a host whose
every rule names a `command:` gate is no repository at all; a sync conflict reported
that something conflicted and never what; and a red required check named the check
and left the reason reachable only by fetching an artifact by hand. Worse, under
`change-auto` the publication *ended* at change-request-open: the host landed the
change later on its own clock, and no node remained alive to report that it had, or
that a check had stopped it.

Evidence travels on the events, and none of it is conditional:

- `push` carries what the push wrote — git's own porcelain and whatever the
  repository's `pre-push` hook printed — as a `log` artifact, with `output` and
  `preserved_log` beside it, for **every** publishing push, accepted or rejected,
  whatever the policy names as its gate. Where the policy does name `pre-push`, the
  same artifact is referenced again from that gate's `gate-verdict`; one run of a
  gate is one artifact.
- `sync-conflict` carries `paths`, the paths git left unmerged, and the hunks it
  renders for them as a `diff` artifact. Both are read out of the tree git had
  already opened, before the attempt is aborted, so neither costs a second merge.
  Every refusal about a conflict names those paths.
- `change-check` already carried the failing check's log; the refusal about it now
  quotes a bounded excerpt of that log beside the check's name, so the diagnosis is
  in the failure and not only behind an artifact id.

Which failure it was is a case rather than a sentence:

```rust
pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented,
                       ChecksFailed, ChecksUnsettled, PushRejected }  // 1 | 2 | 3 | 70 | 1 | 1 | 1
```

`ChecksFailed` is a required check that concluded red, and its `reason` names the
check. `ChecksUnsettled` is the bound elapsing with required checks unsettled, and
its `reason` names the checks still pending — the bound had been a second silent
failure. `PushRejected` is a push the merge path refused, and its `reason` carries
git's own per-ref refusal. All three keep **exit code 1**, which is the code the
contract already fixes for a verification failure: what is new is which verification
it was, and only a caller that branches on the kind can see it. `Error` gains the
matching variants (`ChecksFailed`, `ChecksUnsettled`, `PushRejected`); it is
`#[non_exhaustive]`, which is what makes that additive.

What a publication watches follows the **merge policy**, never what the policy names
as its verification:

- `change-auto` arms the host's own merge and then watches, until the host reports
  the merge — answering `Merged(sha)` with the commit read from the host's own
  answer — until a required check concludes red, or until the bound. It no longer
  answers `Queued` for a change the host is holding.
- `change-direct` asks for the merge itself, so it waits until nothing the host says
  blocks one is still unsettled. A host that declares *no* required check has
  answered, and its answer is that nothing blocks; the merge is then the host's own
  to refuse under its own rules. `change-auto` is where that fails closed, because
  its watch ends at a merge a host holding the change behind an undeclared check
  never performs.
- **`change-open` is the stated exception**: a human decides when a reviewed change
  merges, so there is no bounded wait to have and it settles at change-request-open
  exactly as before. That is a decision, not an oversight. *(Superseded by the
  draft-lifecycle amendment below: `change-open` watches the pushed commit's required
  checks to the same bound, because whether its draft is lifted or kept is decided on
  their verdict — and it takes no merge-queue turn, since it asks for no merge.)*

Watching needs one question the six methods could not ask, so `RemoteHost` gains a
seventh:

```rust
pub trait RemoteHost {                       // the six above, unchanged, plus:
    fn merged_at(&self, cr: &ChangeRequest) -> Result<Option<Sha>>;
}
```

`None` is "not yet" and never "somewhere else". It is **defaulted**, so an
implementation written against the earlier surface still compiles — and defaulted to
`Error::NotImplemented` rather than to `None`, because a host that was never taught
to answer has not said a change is unmerged, and a publication reading it that way
would watch to its bound and then report checks that were never the reason.

`ONEVCS_CHECKS_POLL_SECONDS` defaults to **30 seconds** rather than 5, against the
same hour-long `ONEVCS_CHECKS_TIMEOUT_SECONDS` bound. Each ask is a `gh` subprocess
and at least one API call, and the answer changes when a job finishes rather than
when it is asked about. The override is unchanged.

Finally, a merge the host reports is **recorded on the branch**, as one more
provenance trailer under the configured prefix: `<prefix>Landed-Commit:` carrying
the commit the change reached its base at, written the moment the host reports the
merge, on an otherwise empty commit — the branch's content is exactly what merged. It is read back through `trailer_prefix`
exactly as `<prefix>Recovered-Incomplete:` is, and it is what lets a later reader say
a branch landed because a landing was *recorded* rather than infer it from content
the base might have come by some other way. Writing it is best effort: the change has
already merged by then, and reporting the publication as failed because its own
footnote could not be written would be a worse lie than the missing line.

`onevcs publish` takes the body two ways: `--body` and `--body-file`.
The first is the text as typed and the second is the path of a file holding it,
which is the form a body of real prose arrives in — a shell argument is not where
multi-line Markdown survives. Passing both is refused by name before anything is
published, because two bodies is a caller that meant one of them and a publication
that guessed would open a change request nobody wrote. Neither branch-keyed verb
takes one: `recover` and `publish-branch` are reached by an operator naming a
branch, not by a caller that drafted a body.

**The repository's own merge path is the only verifier, and the rules file no longer
names one.** The approved contract gives every rule and the `default:` a `gate:` —
`checks`, `pre-push`, or a `command:` this crate runs itself. That tier is removed,
runner and vocabulary together.

It was never a second opinion. For a local-first repository a `command:` gate is
literally the same work the `pre-push` hook then does at the publishing push, run
twice against the same tree. For a remote-first one it front-runs the host's required
checks and discards the answer, so a red gate refuses a change CI would have refused
five minutes later and a green one proves nothing CI will not re-prove. Where the
tier is *judged* rather than deterministic the duplication is worse than wasted: one
repository spent three hours on a verdict that never converged, because each roll of
the judge named a different rule and neither roll was the one the merge path would
make. A verifier that runs beside the real one and throws its answer away is worse
than no verifier.

So verification is the repository's, and this crate hands it what it needs rather
than repeating it: the host's required checks for a remote-first identity, the
`pre-push` hook for a local-first one. `onevcs repos --audit-gates` already reports
which of the two covers each identity, and that question matters more now, not less.

**The schema is versioned rather than broken.** A rules file is an operator's
document on their own host, so refusing every `onevcs` command the moment this build
landed — before anything could re-apply their rules — would be a worse failure than
reading a key this build has nothing to do with.

- At **version 1 and 2** a `gate:` on a rule or on `default:` is **accepted and
  ignored**, with one line on stderr naming the file it was read out of. Nothing else
  about those versions changes, and the approved fixture below is still a file this
  build reads.
- At **version 3** there is no such key: `Policy` is `{publication, approvals}`
  exactly, and a `gate:` anywhere is refused as the unknown field it is.

```yaml
version: 3
trailer_prefix: Onevcs-
rules:
  - match: {host: github.com, owner: acme-corp, name: "*"}
    publication: change-open          # local-direct | change-open | change-auto | change-direct
    approvals: required               # required | none
  - match: {path: "~/projects/*"}
    publication: local-direct
default: {publication: change-open, approvals: required}
```

Everything downstream of the field goes with it. `onevcs rules check REPO` prints
`publication:` and `approvals:` with their `(from …)` sources and no `gate:` line;
`onevcs repos` keeps its third column, which is the registry's own detected identity
bar and was never this field. Two of the approved text's event kinds are retired,
because nothing emits them any more:

Event kinds retired: `gate-started`, `gate-verdict`.

What a publishing push wrote is still evidence, on the `push` event, unconditionally
— which is where a `pre-push` verdict always actually arrived.

`FailureKind` and `Error` are **unchanged**, `Gate` included. The exit code the
contract fixes for a verification failure is still `1`, and the vocabulary is fixed
across the three libraries that route on it — so a variant is not renamed because the
tier behind it went away. `FailureKind::Gate` now means the repository's own
`commit-msg` hook turning down the subject a publication would land under, and a host
that took a merge and then reported it unperformed.

`status --json` bumps to **version 3**. `identity.gate` was the rules file's `gate:`
and there is no such key; the top-level `gate` was the last verdict a gate this crate
ran had recorded, and this crate runs none. The second is re-expressed as
`merge_path` — the same question, asked of the verifier that actually rules — read
off the `push` event:

```json
{"merge_path": {"verdict": "pass", "log": "<the preserved log>", "recorded_by": "<session>"}}
```

`verdict` is `pass`, `fail`, or `unrecorded` for a push that recorded no answer.
`identity.gate` gets no replacement: the identity's own detected bar is a different
field on a different document, and merge-path coverage is what `onevcs repos
--audit-gates` reports.

The local merge train (`onevcs integrate`) verified each candidate with the same
`command:` gate, and now verifies with the repository's `pre-push` hook at the push
that publishes the advanced base — the same verifier every other landing of a
local-first identity answers to. Only trains whose rules named a command ever ran
that per-candidate tier: `gate: {kind: pre-push}`, which is what the approved fixture
gives a local-first repository, ran nothing there. An identity whose merge path runs
nothing at all is warned about in the words `onevcs register` already uses, not
refused — a train that refused where a publication does not would send an operator to
raw `git merge`, which is verified by less.

`onevcs recover` still refuses to attest a branch that nothing verified. The guard
asked the rules file whether the resolved policy named `pre-push`; it asks the merge
path itself now, through the same coverage question `onevcs repos --audit-gates`
answers, so the guard, the registration warning, and the audit cannot disagree about
which identities are covered.

**A push that landed and a merge path that could not be read is its own failure.**
Everything a publication does after its publishing push is a read of the *host*, and
until now a read that failed was reported with a kind that says the publication did
not land: a host that would not answer surfaced as `Invalid`, and the work was on the
remote the whole time. Twice in one session a publication settled as failed while its
branch was on the remote and CI was running on it, and the two obvious reactions to
that status — re-running finished work, or reading a chain as still blocked — are
both wrong and both expensive.

So the vocabulary widens by one kind, which is the only thing a router that branches
on the kind can see:

```rust
pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented,
                       ChecksFailed, ChecksUnsettled, PushRejected,
                       PushedUnverified }  // 1 | 2 | 3 | 70 | 1 | 1 | 1 | 1
```

`PushedUnverified` is a publishing push that reached the remote followed by a merge
path this build could not read, and its `reason` names both facts: where the push
landed, and what stopped the read. It keeps **exit code 1**, the code the contract
already fixes for a verification failure, so a process that only reads `$?` sees
nothing change. `Error` gains the matching variant; it is `#[non_exhaustive]`, which
is what makes that additive.

It narrows rather than absorbs. A required check that concluded red is still
`ChecksFailed`, the watch's own bound elapsing is still `ChecksUnsettled`, and a push
the merge path refused is still `PushRejected` — a refused push never reaches the
host reads at all. `NotImplemented` passes through it too: `70` is the code this
repository fixes for a seam with no body, and a seam nobody wrote is not a merge path
that could not be read. And so does `GateFailed`, which the amendment above fixes for
"a host that took a merge and then reported it unperformed": that case shares this
defect's shape — the push landed, and the operator is not told so — but the meaning
of a kind is the contract's, so it is reported here rather than re-pointed.

The one host answer that changes with it is the empty check list. `gh pr checks
--required` says `no required checks reported on the '<branch>' branch` for a
repository that declares none, and `no checks reported on the '<branch>' branch` for a
head nothing has reported on yet — the shape every head wears for the first seconds
after a push. The first is an answer and stays one, so a repository with no branch
protection is readable and publishable exactly as before. The second is a race and is
refused under its own wording, because reading it as the first would wave a merge
through on a head no verification has begun on.

**A merge path that cannot run on this host says so, and that is its own failure.**
Since this crate stopped running a gate of its own, what it knows about a refused
push is what the merge path wrote — and a hook that failed because this host lacks a
tool or a credential read exactly like one that found something wrong with the work.
A router that re-dispatches a worker on every `PushRejected` then spends its retries
on a refusal no worker can fix: the tree was never the problem.

So the merge path gets one line to say it. A merge-path hook that fails because a
required host tool or credential is missing — a failure independent of the candidate
tree — prints exactly one line of the form

    onevcs: host-prerequisite: <what is missing and how to install it>

and a hook emits it **only** for a missing host tool or credential, **never** for a
check whose outcome depends on the tree being pushed: the router on the other side
settles such a refusal without re-dispatching a worker, so a tree-sensitive check that
printed it would let broken work through as a host problem. The line has to *begin*
with the marker — after the `remote:` git puts before what a server-side hook printed
— and name something after it; a hook that quotes the marker in prose has not said
anything.

The vocabulary widens by one kind, for the reason `PushedUnverified` did — a router
branches on the kind, and only a kind can tell it this refusal is not the work's:

```rust
pub const HOST_PREREQUISITE_MARKER: &str = "onevcs: host-prerequisite:";

pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented,
                       ChecksFailed, ChecksUnsettled, PushRejected,
                       PushedUnverified, HostPrerequisite }  // 1 | 2 | 3 | 70 | 1 | 1 | 1 | 1 | 1
```

`HostPrerequisite` serializes as `host-prerequisite` and keeps **exit code 1**, the
code the contract fixes for a verification failure. It is produced exactly when a
refused push's merge-path output carries that line, and its `reason` carries the text
after the marker — what is missing and how to install it — with the same evidence
pointers a `PushRejected` carries: the artifact holding everything the push wrote, and
the preserved log that outlives the tree it ran in. `Error` gains the matching
variant, `HostPrerequisite { reason }`, beside `PushRejected`; it is
`#[non_exhaustive]`, which is what makes that additive. A refused push carrying no
such line is `PushRejected`, exactly as before. `HOST_PREREQUISITE_MARKER` is the one
spelling of the marker, exported so a hook's author, a router, and this crate's own
reader cannot disagree about it.

**`onevcs` knows about the releases that follow a landed change, so an upgrade can
be sequenced behind the release that carries it.** The approved contract ends at the
merge: a change reaches its base and this crate has nothing more to say. So a plan
spanning several repositories had no way to express "this node needs the *released*
thing" as distinct from "this node needs the *work*", and an operator did that
sequencing by hand — holding a node back until they had watched a release go out, or
correcting a worker mid-run when it pinned against something since published.

Three things become knowable per repository: which release targets it has, whether
each is released automatically or needs a human step, and whether a given landed
change has been released yet.

**The style decides the shape of the configuration rather than labelling it.** An
*automated* target carries a probe and is answered by running it. A *human-step*
target carries no probe at all — there is nothing to ask, because the release
happens when a person does something — and is answered by an explicit record a
person writes afterwards. Those are different waits, and `style` is the tag over the
two shapes rather than a field beside them: a `human-step` target naming a `probe:`,
and an `automated` target naming an `action:`, each fail to load, naming the target.
"A human-step target has a probe" is not a state this crate can hold.

The targets live in a new tracked YAML document at one conventional path under the
state root — `$ONEVCS_HOME/releases.yml` — and nowhere else. **`Registry` gains no
release-targets key, and the registry version does not move.** That is deliberate,
and it is the one place this amendment departs from what was asked for.

The registry is *shared host state*: every `onevcs` on a machine reads the one
document, and `store::load` rewrites it in place the moment it migrates. A version
this build writes and an already-released build cannot read therefore does not
degrade that build — it stops it, for every verb, on a host whose operator opted
into nothing, the first time any newer `onevcs` reads the file. An optional key was
considered as the milder form of that and withdrawn for the same reason one step
later: every build already in the field declares `deny_unknown_fields` and always
will, so the moment a host configured a release target, that host's older `onevcs`
would refuse the registry outright. The key would have been safe exactly until
somebody used it. So the registry is not read for release targets, not written for
them, and not touched by this feature in any state, and the document an older build
is handed is byte for byte unchanged whether or not release targets are configured.
Relocating the file buys nothing that would pay for that: `ONEVCS_HOME` already
moves the whole state root, which is every case an override would have served. A
host with no release-targets document at all behaves exactly as it did before there
was one: every repository has no release targets and adopts fast.

**And every document this crate loads from the state root is read leniently.** The
registry, the rules file, the release-targets document, and the per-identity release
record each accept a version *higher* than the newest this build knows, taking the
fields understood and ignoring the keys they have no opinion on; only a version below
the oldest readable one, or a field this build genuinely requires, is refused, and
such a refusal names the field. Whatever this build then *writes back* carries the
keys it did not understand and the version it did not understand, so an older
`onevcs` touching a newer one's state degrades it rather than destroying it, and a
write never lowers a declared version. `deny_unknown_fields` comes off those types
for that, which trades a typo being caught for a host that keeps working: an older
build ignoring a key it cannot honour is degraded, where one refusing the document
stops every verb on the machine. Leniency covers what this build has **no opinion
on** — a key it refuses *by name*, such as the `gate:` version 3 of the rules file
removed, stays refused exactly as it was.

```yaml
version: 1
default:
  adoption: fast                      # fast | published — the global rung
repositories:
  - match: {host: github.com, owner: nickderobertis, name: onevcs}
    adoption: published               # the per-repository rung; unset falls to default
    default_target: crate             # what a consumer naming no target gets
    targets:
      - name: crate
        style: automated
        probe:
          shell: 'npm view onevcs-cli version'
          timeout_seconds: 60
      - name: wheel
        style: automated
        probe:
          script: scripts/probe-released-wheel.sh
          args: []
          timeout_seconds: 60
      - name: container
        style: human-step
        action: "Push the image to the internal registry and record the tag."
```

`match` is the rules file's own `rules::RuleMatch`, with the same first-match-wins
semantics, reused rather than re-declared: two match vocabularies over the same
identities would drift.

**The two probe forms, neither privileged.** Exactly one of `script:` and `shell:`
per automated target; both or neither is refused when the document loads, naming the
target. `script:` is a path relative to the repository root, checked into the
repository being released, and runs as a **direct subprocess, never through a
shell**, from the identity's registered publication checkout at that identity's base
branch — never a run clone, a session worktree, or a branch under review, because a
probe reading a script off the branch a dispatch is authoring is a probe that
dispatch can rewrite. An identity with no registered checkout, or one not on its
base, cannot run that form: the probe answers "not answered" carrying that reason
rather than failing anything. `shell:` is a one-liner configured on this host, run
through `sh -c` in a temporary working directory. Both run under a **mandatory
bounded timeout defaulting to 60 seconds** — `timeout_seconds` is optional and never
unbounded — and with an explicitly constructed environment rather than the caller's
inherited one.

**What a probe prints, and how its answer is read.** One line on stdout and an exit
status: exit 0 with a non-empty first line is that version; exit 0 with empty output
is "no release yet"; anything else — a non-zero exit, a timeout, a spawn failure,
output that is not a single usable line — is **not answered**. A probe's output is
**untrusted data**: it is parsed, and it reaches no shell, no message template, and
nothing later rendered into one.

**"Not answered" and "not released" are different answers and stay different** all
the way up — through the library answer, the command rendering, and the event
payload. A consumer holds indefinitely on the first and never reads it as evidence
that a release has not happened; collapsing the two is the single most damaging
thing this could get wrong.

**The release baseline.** When a publication lands, this crate probes each of that
identity's **automated** targets and records what it found against the landing
commit, in `$ONEVCS_HOME/releases/<identity>.json`. All three answers are persisted
distinctly, as a tagged object rather than a bare version string — a bare string
cannot express the other two, and conflating any pair of them is how a change gets
reported as released when it is not:

```jsonc
"baselines": {
  "crate":  { "<landing_commit>": {"state": "at", "version": "0.12.2"} },
  "wheel":  { "<landing_commit>": {"state": "no-release"} },
  "npm":    { "<landing_commit>": {"state": "unestablished",
                                   "reason": "probe timed out after 60s",
                                   "attempted_at": "2026-08-23T17:04:11.412Z"} }
}
```

Comparison follows the baseline. `At { version }` is released once the probe answers
a version **strictly greater under semantic-version ordering**; until then the answer
is not released, carrying the landing version and the current one, and a version on
either side that is not a semantic version answers "not answered" naming which side
— a string comparison would report a yank or a re-tag as a release. `NoRelease` means
the target had nothing at all when the change landed, so **the first version the
probe ever answers is the release that carries it**, whatever its number: there is
nothing to be strictly greater than, and requiring a comparison would hold such a
change unreleased for ever.

**An unestablished record is never treated as a baseline, and cannot become a
trustworthy one by waiting.** A probe that did not answer at landing left this crate
not knowing what was released then, and a probe that answers a *version* later cannot
repair that — the release carrying this very change may already be included in it. So
`release status` for such a landing answers **"not answered"**, naming that no
baseline was captured, the reason the probe gave then, and that a comparison would be
unsound; it never degrades into a version comparison and is never reported as "not
released". Establishment is re-attempted on later asks, and exactly one later answer
repairs it: a probe answering **`NoRelease`** establishes `Baseline::NoRelease`
soundly and retroactively, because nothing being released now proves nothing was
released at landing. There is no other automatic recovery and none should be added;
the way out is a person's — fix the probe and land again, or adopt fast. A landing
this crate never probed at all is the same state and is answered the same way.

**A landing the host made after its publication ended is reconciled where it is
found.** A `change-auto` publication captures its baselines in the call that watches
for the merge, and a merge that waits on the host longer than that process lives —
or a `change-open` change a person merges later — is never seen by it. So the first
`release status` that decides such a landing from the change request's number in
the base does what the publication would have: it fast-forwards the publication
checkout, captures each automated target's baseline **at that landing commit**, and
records the landing on the stream that opened the change request, after which the
landing reads as a recorded one and is not reconciled again. A reading taken then
stands for the landing only while nothing has been released from it since, so where
a tag in the publication checkout already contains the landing commit — or where
that cannot be asked — each target is recorded `unestablished` with that reason
instead, and `release acknowledge` is the answer. Best effort, like the capture at a
landing: a reconciliation that could not run warns on stderr and is tried again by
the next read.

Nothing is probed at landing for a human-step target, because there is nothing to
probe. What the landing starts for one of those is a wait, measured from the landing
commit's own committer date.

**A human-step release is learned about the only way it can be: somebody says so.**
One acknowledgement per `(identity, target, landing_commit)`, in the *same* document
the baselines live in, so one read answers both styles:

```jsonc
{
  "version": 1,
  "identity": "github.com/nickderobertis/onevcs",
  "baselines":        { "crate":     { "<landing_commit>": {"state": "at", "version": "0.12.2"} } },
  "acknowledgements": { "container": { "<landing_commit>": {
      "version": "2026.8.23",
      "recorded_at": "2026-08-23T17:04:11.412Z",
      "actor": "nick",
      "superseded": [ {"version": "2026.8.22", "recorded_at": "…", "actor": "nick"} ]
  } } },
  "observed":         { "container": { "<landing_commit>": "2026.8.23" } }
}
```

Written with the atomic whole-document replacement and the process-shared lock this
crate already uses for the registry, so a concurrent reader never sees half of it.
`observed` is what makes `release-observed` fire the *first* time a landing is
released and not on every later ask. The actor is `ONEVCS_ACTOR`, otherwise `USER`
or `LOGNAME`, otherwise `unknown`: this operation reaches no `RemoteHost`, by the
rule that keeps `session_holders` off one, so there is nobody to ask. It is
persisted, carried on an event, and printed, so it is checked where it arrives —
one line, not blank, at most 128 characters. `ONEVCS_ACTOR` is this crate's own
knob, so an unusable value there is refused by name as every other `ONEVCS_` knob's
is; `USER` and `LOGNAME` are the environment's, so an unusable one is simply not an
actor and the next source is asked.

It refuses, each naming what to do instead: a target whose style is `automated` —
its version comes from its probe, and a hand-written second answer is exactly the
disagreement this design avoids — a reference that has not landed, a version that is
not a semantic version, and a target the repository does not declare. Recording the
same version again succeeds and changes nothing, re-reporting the existing record
with its **original** timestamp and actor, because a retried command and a second
operator doing the same thing both have to be safe. Recording a *different* version
is **refused**, naming the version already recorded and the invocation that would
replace it — a consumer may already have read the first answer and started work on
it. `--supersede` is that explicit replacement, and it keeps the previous version in
the record's own `superseded` history.

```rust
pub struct ReleasesFile { pub version: u32, pub repositories: Vec<ReleaseRule>,
                          pub default: ReleaseDefault }
pub struct ReleaseDefault { pub adoption: Adoption }
pub struct ReleaseRule { pub r#match: rules::RuleMatch, pub adoption: Option<Adoption>,
                         pub default_target: Option<TargetName>,
                         pub targets: Vec<ReleaseTarget> }
pub struct ReleaseTarget { pub name: TargetName, pub release: ReleaseMethod,
                           pub adoption_instructions:
                               Option<declaration::InstructionTemplate> }
pub struct TargetName(String);                        // TryFrom<String>, validated
pub enum Adoption { Fast, Published }                 // fast | published

/// How this target is released, and therefore how a release of it is learned about.
/// The probe lives on the automated variant, so a human-step target has none to run.
#[serde(tag = "style", rename_all = "kebab-case")]
pub enum ReleaseMethod {
    Automated { probe: Probe },
    HumanStep { action: String },       // what a person has to do, rendered in the wait
}

impl ReleaseTarget {
    pub fn style(&self) -> ReleaseStyle;    // the label, for reporting
    pub fn probe(&self) -> Option<&Probe>;  // always None for a human-step target
    pub fn action(&self) -> Option<&str>;   // …and always Some for one
}
pub enum ReleaseStyle { Automated, HumanStep }        // automated | human-step
impl ReleaseStyle { pub fn as_str(&self) -> &'static str; }
pub enum ReleaseSource { Probed, Acknowledged }      // probed | acknowledged
impl Adoption { pub fn as_str(&self) -> &'static str; }

pub enum Probe {
    Script { script: PathBuf, args: Vec<String>, timeout_seconds: u64 },
    Shell  { shell: String, timeout_seconds: u64 },
}
impl Probe { pub fn form(&self) -> &'static str; }    // `script` | `shell`, as the event spells it
pub enum ReleaseAnswer {
    Released { version: String },
    NoRelease,
    NotAnswered { reason: String },
}
pub enum Baseline { At { version: String }, NoRelease }
pub enum BaselineRecord { Established(Baseline),
                          Unestablished { reason: String, attempted_at: String } }
pub enum ReleaseStatus {
    Released { target: TargetName, style: ReleaseStyle, version: String,
               source: ReleaseSource },
    /// Automated only: a probe answered, and the baseline has not been passed.
    NotReleased { at_landing: Baseline, now: String },
    /// Human step only: it landed, and nobody has acknowledged a release yet.
    /// Neither `NotReleased` (no probe answered) nor `NotAnswered` (no probe failed).
    AwaitingHumanStep { target: TargetName, action: String, since: String },
    NotAnswered { reason: String },
    NotLanded,
}
pub struct Acknowledgement { pub identity: String, pub target: TargetName,
                             pub landing_commit: String, pub version: String,
                             pub recorded_at: String, pub actor: String,
                             pub superseded: Vec<SupersededRelease> }
pub struct SupersededRelease { pub version: String, pub recorded_at: String,
                               pub actor: String }
pub struct RepositoryReleases { pub identity: String, pub adoption: Adoption,
                                pub default_target: Option<TargetName>,
                                pub targets: Vec<ReleaseTarget> }
impl RepositoryReleases {
    /// The target a name selects, or the reason no target answers to it: a caller
    /// naming none gets `default_target`, and a repository declaring none says what
    /// it does declare rather than guessing which artifact is depended on.
    pub fn select(&self, named: Option<&TargetName>) -> Result<&ReleaseTarget>;
}

pub fn release_targets(repo: &str) -> Result<RepositoryReleases>;
pub fn release_latest(repo: &str, target: Option<&TargetName>) -> Result<ReleaseAnswer>;
pub fn release_status(reference: &str, target: Option<&TargetName>) -> Result<ReleaseStatus>;
pub fn acknowledge_release(reference: &str, target: &TargetName, version: &str,
                           supersede: bool) -> Result<Acknowledgement>;
pub fn adoption_for(repo: &str) -> Result<Adoption>;

/// The landing on its own: no release target, and no release configuration read.
pub fn landing_status(reference: &str, repo: Option<&str>) -> Result<Landed>;
```

`landing_status` is the half of `release_status` that is not about a release, and it
exists because the other half refuses. `release_status` decides the landing first and
*then* selects a release target, so a repository that declares none is refused — and a
refusal is undecided, not "not landed". A caller that only has to know whether the work
is on the base gets a real answer here whatever the repository releases, and needs no
release configured to ask. `reference` is the same four-spelling reference
`release_status` takes: a change request's URL, a session token, a branch name, or a
commit. `repo` narrows the question to one repository — the identity key, registered
alias, origin URL, or path every other repository-taking read takes — and `None`
resolves it from the reference alone, exactly as `release_status` does; a reference
belonging to another identity is refused rather than answered under the name of the one
asked about.

`Landed` is `yes` carrying its evidence, `in-part` carrying its evidence and the count
of commits the landing does not integrate, `no`, or `unknown`; `LandingEvidence` is
`recorded-landing`, `change-request`, or `trailer`, each naming the commit that is the
evidence. Those are the values `Recoverable.landed` and `status --json` already carry,
and this hands back that same value unchanged, so the tier that decided an answer
travels inside it. The tiers themselves are `landed.rs`'s and nowhere else's —
`landing_status`, `recoverable`, and the retention rule `onevcs sweep` applies all reach
the one decision — so no two of them can come to answer differently about one branch.

`ReleaseStatus::NotReleased` carries the *baseline* rather than a bare string, so
"no release at landing" is a state it can express, and `now` is empty where there is
no release right now at all — which is what a target answers before its first release
and after a yank. `release_latest` on a human-step target executes nothing: it
answers from the newest acknowledgement across that target's landings, or `NoRelease`
where none has been recorded, and the probe-failure reasons cannot arise for it
because no probe ran. `adoption_for` answers the repository rung when a rule sets one
and the global rung otherwise; it never answers the node rung and never defaults to
`fast` itself, because those two rungs belong to the consumer and a crate that
answered all four would make the chain unreadable from either side. None of the five
takes `Providers`, for the reason `session_holders` does not: what a repository
releases is this host's own configuration and its own record, and there is nothing
there for an implementation of either interface to answer.

Four verbs, each also taking `--json`: `onevcs release targets REPO`, `onevcs
release latest REPO [--target NAME]`, `onevcs release status REF [--target NAME]`,
and `onevcs release acknowledge REF --target NAME --version VERSION
[--supersede] [--json]`. `REPO` is the identity key, registered alias, origin URL, or path
every other command takes, and `REF` is the four-spelling reference `onevcs status`
takes. The approved usage block below is committed verbatim, so — as with every
verb added since it was written — the block a parser is reconciled against is the
one in the inferred-surface record.

Event kinds added: `release-probed`, `release-acknowledged`, `release-observed`.

- `release-probed` — `{identity, target, form, outcome, version, elapsed_ms}`, where
  `form` is `script` or `shell` and `outcome` is `released`, `no-release`, or
  `not-answered`; `version` is present only where a version was answered. **Emitted
  for automated targets only.** A human-step target never produces one, and that
  absence is the observable proof that no probe ran for it. A probe run while a
  publication is capturing its baselines is recorded on that session's own stream;
  every other one is recorded on the identity's release stream.
- `release-acknowledged` — `{identity, target, version, landing_commit, actor,
  superseded}`, emitted when the acknowledge operation records a release.
  `superseded` is the version it replaced, and is absent on a first record.
- `release-observed` — `{identity, target, style, version, landing_commit}`, emitted
  the first time a landing is released — its baseline passed for an automated target,
  its acknowledgement recorded for a human-step one. One kind for both, because a
  consumer renders it as "the release that carried this work" either way, and `style`
  is what says which kind of release that was. `landing_commit` is the only thing
  that correlates it: this event fires long after the dispatch that produced the work
  has ended, outside any session, so nothing downstream can stamp it with a node. It
  is therefore never absent and never abbreviated.

**A probe is not a gate.** Version 0.11.0 removed the `gate:` concept deliberately —
a verifier beside the real one that threw its answer away — and nothing here
reintroduces one. A probe answers what version is out there; it never rules on a
change, never refuses a publication, and never sits between a branch and its merge
path.

Nothing about publication, recovery, integration, or the rules file changes.

**An event says which part of a change's life it belongs to, and a session read is
scoped by that rather than by enumerating kinds.** The envelope names *what*
happened and the filter grammar matches a kind glob, so a consumer that wanted "the
review of this change" wrote `change-*` — a spelling that is right until a kind is
added to that part of the life and every consumer's filter silently stops covering
it. So the envelope carries a `phase`, and the filter matches it.

Four phases over one change — the work is made, it is brought together with the
base it is going onto, it is proposed and ruled on, and what carries it is released
— and every event kind is in exactly one of them:

```text
development  session-opened fetch lock-wait lock-acquired commit-preserved
             branch-preserved recovery-attested session-closed push:own-branch
             worktree-provisioned worktree-provision-failed branch-replaced
integrate    merge-queued merge-completed sync-conflict push:any-other-branch
             branch-superseded branch-retired gate-run:pre-push
             stack-base-assembled base-merge base-arrived
review       change-opened change-drafted draft-lifted change-described
             change-check change-merged draft-lifted-early draft-kept-for-review
             checks-settled gate-run:required-checks review-comments-read
             review-reply-posted change-standings-read change-retargeted
             change-reopened change-closed merge-armed publication-resumed host-wait
             remote-calls
release      release-probed release-acknowledged release-observed
```

Three entries there are judgement rather than bookkeeping. `recovery-attested` is
`development` because it repairs the preserved branch *before* that branch may enter
a merge path at all. `branch-preserved` is `development` for the mirror of that reason:
putting a branch on its origin under its own name proposes nothing and integrates
nothing, and a `local-direct` identity has no Review phase for it to be in. And `push` is the one kind that appears twice: a push of the
session's own branch is the work being made, and a push of anything else — the base
a `local-direct` squash lands on, the base a merge train advanced — is that work
being integrated.

**The producer stamps it, and `push` is why.** Every other kind's phase is a fact
about the kind; a push's is a fact about the branch it updated, which is known where
the push is made and nowhere else. So `Phase::of` answers for every kind but one and
answers `None` for `push`, and the producer supplies that one. The field is
**additive inside `v: 1`**: a build that predates it reads an envelope of a kind it
knows carrying it exactly as it read one without — the envelope types declare no
`deny_unknown_fields`, and never will — and a build that has it reads an envelope
without one at the phase the kind decides. The fixture in full:

```json
{"v": 1, "ts": "<RFC3339, millisecond, UTC>", "stream": "<unique id per producing process>",
 "seq": 42, "source": "agentgraph|vcs|pipeline", "kind": "<event kind>",
 "phase": "development|integrate|review|release",
 "labels": {"run_id": "R", "round": 2, "node": "service", "step": "implement",
            "member": "worker", "persona": "engineer"},
 "payload": {}, "artifacts": [{"id": "a-91", "kind": "log", "bytes": 21400}]}
```

**`phase` is a matcher field, which is the extension the grammar already names.**
The grammar is fixed across `onevcs`, `oneagentgraph`, and `onepipeline` and carries
no version, and the recorded way to extend it is "a new matcher field agreed in the
same place, which an older build already refuses rather than misreads". This is one:
exact equality, like `source`, unset asking nothing, and a spec naming a phase that
is not one of the four refused where the spec is read.

```yaml
include:                              # everything the change request's review wrote
  - {phase: review}
```

**Which phases a session *has* is derived here rather than configured.** A consumer
should not have to know that a `local-direct` repository never opens a change
request, or that a repository nothing releases never emits a release event, in order
to write a filter that is not silently empty. So `EventStream` resolves the phases
that session can produce, from what this host already knows:

- `development` and `integrate` always. Every session makes work and integrates it.
- `review` only where the resolved merge policy is not `local-direct` — the one
  policy that opens no change request.
- `release` only where `$ONEVCS_HOME/releases.yml` configures targets for that
  session's identity. A repository with no targets releases nothing, so there is
  nothing for the phase to admit.

Naming an unsupported phase **explicitly** is a refusal that names that phase, for
the reason every other unusable filter is refused where it is read: a filter that
silently admits nothing is an answer a consumer acts on without being told it asked
for something else. Naming none — the default read — takes the supported phases and
drops the rest **in silence**, because nothing was asked for and nothing was denied.
A repository that configures no release targets therefore reads exactly what it read
before there were phases.

This is the typed reader's, and `onevcs events` is deliberately the other rendering
again — as it already is for the two refusals an unfiltered read does not make. The
command is a reader of *one file's bytes*, printing what the producer wrote; the
scoping above and the correlation below are a join across two streams and a question
about a repository's rules, neither of which a byte-for-byte subset of one file can
express. The command takes a `phase` matcher like any other, because the grammar is
one grammar.

**A session read includes the releases that followed its own landing.** The release
events of a repository are recorded on that repository's own stream rather than on
any session's — they fire long after the dispatch has ended — and the only thing
that correlates one to a piece of work is its `landing_commit`. `onevcs` already
holds both halves: the session record names the identity, and the landing evidence
for that session's branch names the commit. So where `release` is a supported phase
and the read selects it, `EventStream` **also** hands back that identity's
`release-observed` and `release-acknowledged` envelopes whose `landing_commit` is
that session's own landing commit, and nothing else of that stream:
`release-probed` is not duplicated, and another landing's release is absent.

Three things about that are load-bearing. The join is performed **inside `onevcs`**,
so no consumer derives, spells, or is handed the address of the identity's release
stream — which is private, and stays private. Every envelope keeps the `stream` and
`seq` its producer wrote, so nothing is renumbered and per-stream gap detection is
unchanged; the correlated events are a deliberate *subset* of that second stream,
which is a consumer's one rule here — a gap in it is the correlation rather than
loss, and gap detection remains meaningful on the session's own stream, which is
whole. And the set **grows after `session-closed`**: a release happens when it
happens, so a reader kept open, or one re-opened later, answers with whatever has
been recorded since. That is the whole of the wait — which release a consumer waits
*for* is already decided by `fast` versus `published` adoption, and nothing here adds
a second way to configure it.

**A retried session says which session superseded it.** A branch that a run left
behind is continued by the next session over the same name, and until now the two
records had nothing between them: two run clones of one branch, one holding the
work that landed and one holding work that never did, and no way to tell which
answered for the branch. Measured, on 2026-08-23: a change that had merged reported
`landed: no, decided by: content comparison`, from the superseded clone, under the
branch, under both session tokens, and under the change request's URL — an answer
that reads as "there is work here, publish it" for work the base already carried.

So the older record carries `retried_by`, naming the session that continued its
branch, written when that session opens. Everything that answers what became of a
session or a branch — `status` in each of its four reference spellings, `release
status`, and the library forms of both — follows that chain to its newest record and
takes *its* landing evidence.

A link is a claim about this host's own state, so it is refused where it is written
if the target is not a session record on this host, belongs to another identity, or
would close a cycle. And a chain that is nevertheless unfollowable — a record
removed underneath one, an edge across identities, a cycle — **stops and answers
`unknown`**. Never the last valid record's answer, and never a decided `no`: the
whole point is that a wrong `no` here is the answer somebody pastes a publication
under.

**A lifecycle write preserves every field it does not own.** A session record is
written by several processes — the opening that supersedes it, a close, a
publication, a retirement — and each read it long before it writes. So every write
of a record that already exists takes that session's own exclusive lock, re-reads
the record under it, changes only the fields that writer owns, and saves: every
other field survives, `retried_by` and the keys a newer build wrote that this one
does not know included. Measured on onevcs#263: a retirement closed a session by
saving the copy its census had read, and erased the `retried_by` link a retry had
written in between. The record's shape does not move — it stays at version 3.

```rust
pub enum Phase { Development, Integrate, Review, Release } // this crate's own declaration
impl Phase {
    pub fn as_str(self) -> &'static str;         // development | integrate | review | release
    pub fn every() -> [Phase; 4];
}
pub trait PhaseOf {                              // this crate's mapping over its own kinds
    fn of(kind: EventKind) -> Option<Phase>;     // None for `push` alone, whose target decides it
}
impl PhaseOf for Phase {}                        // so the call is still spelled `Phase::of(kind)`
// Three declared types each gain one field, and nothing else about them moves:
//   Envelope       pub dimensions: Dimensions         // `{ pub phase: Option<Phase> }`, stamped by the producer
//   EventMatcher   pub fields: MatchFields            // `pub phase: Option<Phase>`, exact equality, as `source` is
//   SessionRecord  pub retried_by: Option<SessionToken> // the session that superseded this one
```

Nothing about publication, recovery, or the rules file changes.

**A repository declares what it publishes, in its own root, and `onevcs` reads it.**
The release surface above is the *host's* half: `$ONEVCS_HOME/releases.yml` says what
this host waits on, per repository, and somebody writes it by hand for every
repository in the plan and rewrites it whenever any of them changes what it ships.
The other half was never a document this crate had a notion of. Six repositories
already carry a file at their own root saying what they publish — in five different
shapes, read by nobody but a person. So `onevcs` gains the producer half: one
canonical schema, a typed value, and the checks that refuse a declaration nobody
could act on.

**The two documents stay two formats, and that is the point rather than a debt.** A
repository declares **what it publishes**; a host declares **what it waits on**. They
answer different questions from different sides, they are written and reviewed by
different people at different times, and neither is derivable from the other — a host
waits on a target a repository has not published yet, and a repository publishes
things no host in the plan waits on. Reconciling them into one format would make one
of those two facts unstateable. So `releases.yml` stays YAML and host-side, matched
across repositories on `RuleMatch`; the declaration is TOML and repository-side, about
one repository and nothing else. TOML because these files are mostly *prose* — the
reasoning about what is a target and what deliberately is not is the most valuable
thing in them and lives as comments — and because every repository that writes one is
already parsed by Cargo, while a host-side reader in Python has `tomllib` in its
standard library.

**Deciding between the two is not this.** What a repository's targets *are*, when a
producer declaration and the host document both have an opinion, is a later question
and is answered nowhere here. This reads the producer's document, validates it, and
renders it; a host with no declaration anywhere behaves exactly as it did before there
was one.

The document is one TOML file at the repository root named `release-targets.toml`.
The name is fixed, because a consumer reads it across repositories it does not own
and a location it would have to be told is a location it cannot discover. Top-level
keys come before any table, which TOML requires:

```toml
schema_version = 3
probe = "scripts/release-probe.sh"   # optional; the script that answers what a
                                     # registry currently serves for one `id` below

# One table per consumable artifact, in publication order.
[[target]]
id = "crate:onevcs"
name = "crate"
what = "The library and the `onevcs` binary, as a Rust dependent takes them."
published_by = ".github/workflows/release.yml — the publish-crate job, under Cargo.toml's [package] name."
manifest = "Cargo.toml"
covers = []
adoption_instructions = "{% block adopt %}Move the pin onto {% if version %}{{ version }}{% else %}the release, once it is out{% endif %}.{% endblock %}"

# Optionally, artifacts this repository once published and does not any more.
[[retired]]
id = "pypi:onepipeline-ui-cli"
why = "What the wrappers released up to v0.1.0. Nothing here publishes it again."
```

Every field, and nothing beyond them — the schema is exactly what the plan fixed, with
no field invented beside it:

| Key | Required | What it is for |
| --- | --- | --- |
| `schema_version` | yes | The schema this document is written against. `3` is what a producer writes today; `1` is still read, and the two steps between them are the npm scoped form and the per-target adoption instructions below. It is the first key, before any table, because TOML puts every top-level value ahead of the first `[table]` and a reader has to know the version before it reads the shape. |
| `probe` | no | The script, relative to the repository root, that answers what a registry currently serves for one `id`. A repository whose targets are answered some other way declares none. |
| `[[target]]` | at least one | One consumable artifact: something a dependent names in order to depend on it. Their order is publication order. |
| `target.id` | yes | `<registry>:<name>`, where `<name>` is exactly what that registry serves — including an npm scoped package, so `npm:@oneharness/cli-linux-x64` is an identifier a producer may declare. The qualification is load-bearing: `onevcs-cli` is both a PyPI project and an npm package published from one repository on two cadences, so the bare name is two artifacts. |
| `target.name` | yes | The short name, unique in the file. It is what `$ONEVCS_HOME/releases.yml` calls this target and what a plan node's `consumes` map names, and it is `TargetName` — the same validated type every release command and every release record already uses, not a second name type beside it. It cannot be derived from `id`, because one repository publishes both `pypi:onejudge-cli` and `pypi:onejudge`. |
| `target.what` | yes | One sentence saying what a dependent gets. |
| `target.published_by` | yes | The workflow and job that publish it, and the manifest its name and version come from. |
| `target.manifest` | no | The manifest, relative to the repository root, this target's version is read from. |
| `target.covers` | no | Registry-qualified ids this target's release also ships and that are **not** targets of their own, because nothing depends on one by name — the per-platform packages an npm launcher resolves at its own exact version. A list of ids rather than a pointer at a manifest field, so a reader parses one shape. |
| `target.adoption_instructions` | no | **Schema version 3 and above.** The minijinja template a consumer of this target is instructed by. Producer knowledge: what one repository's adoption asks of a dependent is a fact that repository knows and a dependent would otherwise guess. Absent means the consumer's own default. |
| `[[retired]]` | no | An artifact this repository once published and does not any more, recorded rather than deleted so a consumer still naming it is told it is gone. |
| `retired.id` | yes | The identifier that is no longer published. |
| `retired.why` | yes | Why it is not published any more, and what replaced it if anything did. |

**Refusing well is most of the value.** These documents are written once per
repository and then read by machinery, so a refusal a person can act on is what stops
a sixth shape appearing. Every refusal names the document and where in it the problem
is — the TOML reader's own line and column for a field, and the entry's position and
identifier for anything only a whole document can be wrong about. Refused: no
`schema_version`, or one below `1`; a key this schema does not declare, at the version
this build knows; a missing required field; an `id` or a `covers` entry that is not
`<registry>:<name>` with a name spelled in the alphabet a registry serves, or that
opens an npm scope it does not finish; a `name`
that is not a `TargetName`; two targets taking one short name, or one identifier; a
declaration with no `[[target]]` at all — because a consumer cannot tell that from
nobody having said anything; a `covers` entry that is also a declared target, or that
two targets both cover; a `[[retired]]` entry that a `[[target]]` publishes, or that
another retires; a blank or multi-line `what`, `published_by`, or `why`; and a `probe`
or `manifest` that is absolute, names a drive, or leaves the repository root.

**A path is refused on how it is spelled, and every platform refuses the same one.**
`probe` and `manifest` both name something a *checkout* carries, and the checkout may
be on any machine a consumer runs on, so what a path may be is decided on the text
rather than by asking that machine's own path type. Both separators are separators —
`../elsewhere` and `..\elsewhere` are one refusal, not one refusal and one filename —
a leading separator is absolute whether or not the reader's platform calls it that,
and a leading drive letter (`C:\…`, and the drive-relative `C:…`) names a location on
whoever resolves it. Six repositories share one document; a path that meant a place in
a checkout on one reader's platform and something else on another's would be worse
than one that is refused on either.

**The registry half of an identifier is an open vocabulary.** `crate`, `pypi` and
`npm` are what this repository's own probe answers for, but six repositories write
these files and a closed set at this boundary would refuse an artifact somebody
genuinely publishes with no way to grant an exception. What is closed is the *shape*.

**The name half is what the registry serves, and an npm scoped package is one of
those.** A name is either a plain one — a letter or a digit, then letters, digits,
`-`, `_`, `.`, `@`, `/` — or the scoped form `@scope/name`, whose scope and package
are each a letter or a digit followed by letters, digits, `-`, `_` and `.`. It is
spelled out here rather than left to a reader's sense of what a registry serves
because a producer has to be able to tell, before writing a declaration, whether the
identifier they publish under is expressible: npm really does serve
`@oneharness/cli-linux-x64`, and a grammar refusing it would make a producer choose
between declaring artifacts npm does not publish and hiding ones it does. A leading
`@` therefore commits a name to the scoped form and is decided there in full, which
is what refuses `@`, `@/cli`, `@scope/`, and a second slash — none of them names
anything, and reading them as a plain name that happens to start with an `@` would
accept all four.

**A declaration is read leniently above the versions a build knows, and strictly at
every one of them.** A document declaring a later `schema_version` is read as the
newest shape the reader knows, with whatever it names beyond it ignored, so a
consumer one release behind still learns what a repository one release ahead
publishes. At a version the reader knows the keys of — `1`, `2` and `3`, of which the
first two declare one key set and the third adds `target.adoption_instructions` to it —
an unrecognized key is refused *by name*, and the refusal names the version
the **document** declared rather than the newest one, because a typo is the likeliest
defect in a hand-written document, reading `manifset` as an absent `manifest`
publishes an answer nobody declared, and the person who has to fix it wrote against
the schema their own file names.

**Version 2 is the npm scoped form, and version 1 does not stop being readable.**
The keys are identical; what moved is which identifiers a `target.id` or a `covers`
entry can express. A producer declaring `2` is saying "there may be a spelling in
here a build one release behind cannot read", which is the whole of what the number
is for. A declaration still at `1` is read as it always was — scoped identifiers
included, because six repositories carry a committed declaration each and several
already name a scoped package at version 1; refusing those retroactively would
withdraw a name npm genuinely serves from the producers this form exists for. So the
version is what a producer *states* about their document, not a second gate the
identifiers are put through. Move to `2` when you name a scoped package, so a reader
can tell what it is holding.

**Version 3 is the per-target adoption instructions, and versions 1 and 2 do not stop
being readable.** It is the first bump that adds a *key*, so unlike version 2 it is not
something a producer may leave unstated: a declaration at `1` or `2` carrying
`adoption_instructions` is refused **by name**, and a declaration at `3` read by a
build that writes `2` is read as the shape that build knows with the field ignored —
the lenient-forward rule above. Move to `3` when you declare them.

**What a consumer does when a release arrives is producer knowledge, and
`target.adoption_instructions` is where it is said.** A consumer that adopts a
dependency early launches its work against a git pin, and what it does when the release
lands is usually "move the pin to the released version" — but a repository whose
adoption has a rule of its own is exactly the repository a dependent cannot guess about,
and guessing has been wrong. So the instruction is declared per target, by the producer,
beside everything else that repository says about what it publishes.

**`InstructionTemplate` is a newtype and deliberately not `Prose`.** Prose is capped at
400 characters, refuses every control character, and is the one line an entry is
rendered beside; a template carrying `{% if version %}` and `{% block %}` is multi-line
by construction. It is validated in its `TryFrom<String>` the way every other newtype
here is: **non-empty, at most 4000 bytes, and it parses as a minijinja template** — so a
producer's syntax error is refused where the declaration is read rather than at a
consumer's render, on a machine the producer will never see. What a template renders
*against* is not checked here: the variables belong to the consumer that renders it, and
a build refusing a name it did not recognize would refuse variables a consumer has and
this crate does not.

**A target still overrides whole, and composition is obtained inside the template
instead.** `ReleaseTarget` gains `adoption_instructions` too, carried across from the
declaration by the same step that turns a declared target into one this host waits on,
so `release_targets`' `targets[..].adoption_instructions` is the template that survived
the three layers. Layer 3 still replaces a target **whole** — a half-host, half-producer
target is a probe nobody wrote — and composition is obtained *inside* minijinja instead,
which is why a template engine rather than a format string: the producer's template is
registered in the environment under the name **`producer`**, and a host template may
begin `{% extends "producer" %}` and override named blocks. The producer's template
declares them: `{% block adopt %}`, `{% block verify %}`, `{% block caveat %}`. A host
template naming no `extends` replaces wholly, exactly as today. So composition is the
consumer's explicit act rather than something the resolution does to every target.

**`{% if version %}` has to work with the version absent**, and it is made expressible
rather than merely documented: a renderer passes minijinja `none` rather than `""` when
the version is unknown, so `{{ version }}` renders empty and `{% if version %}` is the
only way a template tells the two apart. At a fast node's first render the version is
genuinely unknown — the node launched before the release existed, which is the
definition of fast adoption rather than a gap to close.

**Rendering is not on this crate's surface.** This crate carries the template through
the declaration and the three layers and stops there. One function renders, in the
consumer, so a template cannot render differently in the two places a consumer uses one;
the variables it renders against are that consumer's, and a second renderer here would
be a second answer to what a producer wrote. `onevcs release declaration` prints a
declared template as the producer *wrote* it, for the same reason.

**What a declaration can hold, it can mean.** Every field that a document is
refused over is a validated type rather than a bare scalar: `TargetName` for the
short name, `RegistryId` for an identifier, `Prose` for the three sentences, and
`RepositoryPath` for the two paths. So a refusal is made in one conversion — which
is also how it gets the TOML reader's own line and column — and a `Declaration` a
caller *built* cannot hold a blank `what` or a manifest on the reader's own machine.
`schema_version` is the one bare number, and deliberately: it has to hold a version
this build does not know, because reading a later schema leniently is the promise the
document makes to a consumer one release behind.

**A valid declaration round-trips, and a producer's comments do not.** Rendering
answers the declaration and nothing that was written around it, so reading and
rendering yields a document that reads as the same declaration — and writing that
result over a producer's own file deletes the reasoning in it. Rendering is for
*producing* a declaration; editing one is a job for a person. It holds what it was
handed to a document's own checks before writing it, so it answers a document that
reads back or a refusal, never one that does not.

```rust
pub mod declaration {                                 // the producer's half
    pub const FILE: &str = "release-targets.toml";
    pub const SCHEMA_VERSION: u32 = 3;        // the version a producer writes
    pub const OLDEST_SCHEMA_VERSION: u32 = 1; // the oldest a consumer reads
    pub struct Declaration { pub schema_version: u32, pub probe: Option<RepositoryPath>,
                             pub targets: Vec<DeclaredTarget>,
                             pub retired: Vec<RetiredArtifact> }
    impl Declaration {
        /// The target one short name selects, if this repository declares it.
        pub fn target(&self, name: &TargetName) -> Option<&DeclaredTarget>;
    }
    pub struct DeclaredTarget { pub id: RegistryId, pub name: TargetName,
                                pub what: Prose, pub published_by: Prose,
                                pub manifest: Option<RepositoryPath>,
                                pub covers: Vec<RegistryId>,
                                pub adoption_instructions: Option<InstructionTemplate> }
    pub struct InstructionTemplate(String);           // TryFrom<String>, one minijinja template
    pub struct RetiredArtifact { pub id: RegistryId, pub why: Prose }
    pub struct RegistryId { /* registry, name */ }    // TryFrom<String>, `<registry>:<name>`
    impl RegistryId { pub fn registry(&self) -> &str; pub fn name(&self) -> &str; }
    pub struct Prose(String);                         // TryFrom<String>, one non-blank line
    pub struct RepositoryPath(PathBuf);               // TryFrom<PathBuf>, inside the repository
    impl RepositoryPath { pub fn as_path(&self) -> &Path; }
}

pub fn read_release_declaration(path: &Path) -> Result<Declaration>;
pub fn validate_release_declaration(document: &str, origin: &str) -> Result<Declaration>;
pub fn render_release_declaration(declared: &Declaration) -> Result<String>;
```

`path` is either a repository's root or the `release-targets.toml` in it — a path
rather than the identity spelling every other verb takes, because this reads a file a
*checkout* carries and a repository this host has never registered is exactly the case
a consumer asks about. A repository carrying no declaration is refused rather than
answered with an empty one: "this repository publishes nothing" and "nobody has said
what this repository publishes" are different answers, and a consumer waiting on a
release acts differently on each. `validate_release_declaration` is the half that
touches no filesystem, for a caller that fetched a declaration or is about to write
one; `origin` is what its refusals name the document by. None of the three takes
`Providers`, for the reason the five above them do not.

One verb renders it: `onevcs release declaration PATH [--json]` — the table and the
value. Rendering a declaration back *as TOML* is deliberately a library call and not
a third flag, because a producer's comments are not this crate's to keep and a verb
that wrote one over their own file would delete the reasoning in it; a caller
producing a declaration has no comments to lose. The verb adds no capability a
linking consumer cannot reach, which is the rule this whole surface is built to:
`onepipeline` links this crate rather than spawning it, so consumer-side discovery
reachable only by running a binary is unreachable from the consumer that most needs
it.

No event kind is added: reading a file is not something that happens to a change.
Nothing about the host document, publication, recovery, integration, or the rules file
changes.

**A repository's targets come from three layers, and their order is fixed rather
than a consequence of read order.** The amendment above deferred one question: what a
repository's targets *are* when a producer declaration and the host document both
have an opinion. This answers it. The host document stops being the only source of
targets and becomes the layer that stands in for, and overrides, what a repository
declares — so a repository that declares what it publishes is discoverable without
this host being told the same thing twice, and a host that disagrees still wins.

`release_targets` resolves the three in exactly this order, and every other release
answer — `release_latest`, `release_status`, `release_discovery`, and the baselines a
publication captures — is taken over the set it resolves:

1. **The producer's declaration.** The `release-targets.toml` at the repository's own
   root contributes one target per `[[target]]`, in the document's own publication
   order. It is read from the identity's registered publication checkout **on its base
   branch** — the one checkout a script probe may be read from, and for the same
   reason: a declaration read off the branch a dispatch is authoring is a declaration
   that dispatch can rewrite, and what a repository publishes is not a fact a change
   under review gets to assert.
2. **A consumer's declaration, standing in.** A target this host's `releases.yml`
   names that the producer does not declare is **added** to the set, after the
   producer's own. That is
   what a host has always been able to say and still says: a repository that ships no
   declaration, or one this build cannot read, is described by the host exactly as it
   was before a producer declaration existed.
3. **A consumer's override.** A target both name — matched on the short name, which is
   the one vocabulary a `TargetName` already is — is the **host's**, whole, and it
   keeps the producer's position in the order. An override replaces rather than merges
   field by field: a target is `{name, style, body}` and a half-host, half-producer
   target is a probe nobody wrote. Overriding is how a host runs a probe differently
   from the way the repository publishes it.

A producer target this host does not name **survives**, which is the whole of what
makes layer 1 worth having. A host that does not consume what a repository declares
says so, once, per rule:

```yaml
version: 1
default:
  adoption: published
repositories:
  - match: {host: github.com, owner: nickderobertis, name: onevcs}
    declaration: ignore               # merge (the default) | ignore
    default_target: crate
    targets:
      - name: crate
        style: automated
        probe:
          shell: 'cargo search onevcs --limit 1'
          timeout_seconds: 60
```

`declaration: ignore` drops layer 1 for that rule, so its own targets are the whole
answer — which is exactly what a rule answered before there was a producer half. It
is per rule and not global, because a host consumes one repository's declaration and
distrusts another's.

**A declaration this build could not read is not a repository that declares
nothing**, and the answer carries which of the three it was. That is the same
distinction `ReleaseAnswer::NotAnswered` keeps one layer up, at the layer where
targets are discovered rather than probed: a consumer that read "no targets" from a
repository whose declaration failed to parse would stop waiting for a release that is
coming. So every refusal about a target that is not there says the declaration could
not be read and why, `release targets` and `release discover` both render the state,
and it is a value in the library answer rather than a line of prose.

**A declared target is answered by the declaration's own `probe`, given the target's
`id`.** That is the contract the canonical schema already fixes — one script, one
registry-qualified identifier, one answer — so a declared target becomes an
`Automated` one whose probe is `Script { script: <the declaration's probe>, args:
[<the target's id>] }` under the default bound. A declaration naming **no** `probe`
leaves this build nothing to run, so its targets are `HumanStep`: the release is
learned about the only way it can be, by somebody recording it with `release
acknowledge`.

```rust
pub struct ReleaseRule { /* …as above… */ pub declaration: Option<DeclarationPolicy> }
pub enum DeclarationPolicy { Merge, Ignore }          // merge | ignore
impl DeclarationPolicy { pub fn as_str(&self) -> &'static str; }

/// What the repository's own declaration said, or why there is no answer from it.
pub enum DeclarationSource {
    Declared { document: PathBuf, declared: declaration::Declaration },
    Undeclared { looked_in: PathBuf },
    /// Never "it declares nothing": the targets beside this may be fewer than the
    /// repository publishes.
    Unreadable { reason: String },
}
impl DeclarationSource {
    pub fn as_str(&self) -> &'static str;             // declared | undeclared | unreadable
    pub fn declared(&self) -> Option<&declaration::Declaration>;
    pub fn unreadable(&self) -> Option<&str>;
}
pub enum TargetSource { Declared, Host, Override }    // declared | host | override
impl TargetSource { pub fn as_str(&self) -> &'static str; }

// `RepositoryReleases` gains the two fields that say where its targets came from,
// and nothing else about it moves:
//   RepositoryReleases   pub declaration: DeclarationSource
//                        pub sources: BTreeMap<TargetName, TargetSource>

pub struct Discovery { pub releases: RepositoryReleases,
                       pub released: Vec<TargetRelease> }
pub struct TargetRelease { pub target: TargetName, pub style: ReleaseStyle,
                           pub answer: ReleaseAnswer }

pub fn release_discovery(repo: &str) -> Result<Discovery>;
```

`release_discovery` is one call rather than one per target, because a node holding on
a dependency has to ask about every target that dependency publishes and a caller
that looped would have the three layers resolved once per target. Each target is
answered exactly as `release_latest` answers it, so the two cannot disagree about
one. It takes no `Providers`, for the reason the six above it do not.

One verb renders it: `onevcs release discover REPO [--json]` — the same table
`release targets` prints, with what each target has released beneath it. It adds no
capability a linking consumer cannot reach, which is the rule the whole surface is
built to.

A host that has configured no release targets and whose repositories declare none
answers exactly what it always did: no targets, the global adoption rung, and
`declaration` saying which of *undeclared* and *unreadable* that host is in.

**A publication can open its change request as a draft, carrying a machine-readable
reason it is not ready.** A consumer that adopts a dependency early launches work
against a git pin, and the work can go all the way to a change request without the
one step that would make that pin permanent — merging it. The draft state is what
makes launching early safe: the work lands as far as it can and stops short. This
crate had no draft concept before this amendment; every earlier use of the word here
is about drafting a change request *body*, which is a different thing and keeps its
name.

```rust
// onevcs::publish, exported from the crate root
pub struct DraftReason { pub awaiting: String, pub target: TargetName,
                         pub reference: String, pub because: String }
impl DraftReason { pub fn checked(&self) -> Result<()>; }   // renders on one line

// PublishRequest gains one field, defaulting to None — today's behaviour for every
// existing caller — and ChangeSpec gains the same one:
//   PublishRequest   pub draft: Option<DraftReason>
//   ChangeSpec       pub draft: Option<DraftReason>

pub trait RemoteHost {                       // the seven above, unchanged, plus:
    fn ready_for_review(&self, cr: &ChangeRequest) -> Result<()>;
    fn is_draft(&self, cr: &ChangeRequest) -> Result<bool>;
}
```

*(The `DraftReason` struct declared above is superseded by the held-draft amendment
below, where it becomes a two-variant enum whose `awaiting-release` variant carries
these four fields unchanged in meaning; everything else in this block stands.)*

`PublishOutcome` gains one ending, `ChangeDraft(Url)`, deliberately not folded into
`ChangeOpen`: the two differ in whether the change can land, which is the one thing a
consumer acts on, and folding them would leave every exhaustive match compiling while
meaning something else. `GitHub` implements the two methods as `gh pr ready` and
`gh pr view --json isDraft`, and `open_change` passes `--draft` when the field is
`Some`. Both trait methods are **defaulted to `Error::NotImplemented`**, exactly as
`merged_at` is: the seam stays additive, and a host that was never taught to answer
has not answered `false`.

`DraftReason::checked` is public for the reason `MergePolicy::narrow`, `FailureKind::of`
and `Subject` are: it is a rule of publication rather than of any one implementation of
it, so a supplied `Vcs` applies *that* rule at its own boundary rather than a
restatement that could accept what the real one refuses. It is a method rather than a
conversion because the contract fixes the four fields as public and settable, so there
is no constructor for a check to live in. Every field of a reason is printed — into a
refusal, into the record a consumer reads back — so what it decides is whether a value
renders as itself: nothing empty, and nothing carrying a control character.

**A branch published as a draft is unmergeable in that state, and this crate keeps it
so.** The publication stops at `ChangeDraft` under every change policy: nothing merges
it, arms the host's own merge on it, takes the identity's merge queue, or advances a
base from it. `MergePolicy` is **not** extended — drafting is orthogonal to how a
change lands — and `local-direct` refuses a `DraftReason` by name at the boundary,
because it opens no change request at all and would land the work carrying the very
pin the draft exists to hold back.

*(The sentence that follows, and the statement in the held-draft amendment below that a
reasonless publication lifts a held draft on the spot, are superseded by the
draft-lifecycle amendment below: a publication carrying no `DraftReason` is no longer an
ordinary ready change request that lifts any draft it adopts. It opens or adopts the
change as a draft awaiting its checks and lifts it only on their verdict, or keeps it for
review; under `drafts: {disabled: true}` it behaves exactly as stated here.)*

**A publication carrying no `DraftReason` is what lifts the draft**, which is why
there is no separate verb for it: the caller that republishes with the pin moved is
saying the reason no longer holds. It is idempotent because the host decides — a
change that is not a draft is asked for nothing, so a second publication makes no call
and reports exactly what the first one did. *(The clause "there is no separate verb
for it" is superseded by the held-draft amendment below: a reasonless publication
still lifts a draft exactly as stated, and `onevcs change ready` is the same lift asked
for on its own, because a session holding its own draft needs to lift it without
landing anything.)*

**Where the reason lives: the publication record, and only there.** It is emitted as
`change-drafted` beside `change-opened` on the session's own event stream, with
`draft-lifted` when `ready_for_review` succeeds. **Nothing is written into the change
request's body** — not under a marker heading, not anywhere. A body is prose a
reviewer reads and a drafting caller may rewrite, so deciding a control action from it
would turn an editorial act into one. The cost is recorded rather than worked around:
somebody looking at the draft change request without access to this host's state root
sees that it **is** a draft and not why.

The command line takes no draft. The reason is four machine-readable fields a caller
composes, and this surface is the library's. *(Superseded by the held-draft amendment
below, which gives the command line one of the two kinds of draft: `onevcs publish
TOKEN --draft` opens a draft the session itself holds, whose reason is one line a
person types. The release-awaiting kind stays the library's, for the reason stated
here.)*

Event kinds added: `change-drafted`, `draft-lifted`.

Both belong to the `review` phase, beside `change-opened`.

- `change-drafted` — `{url, id, base, awaiting, target, reference, because}`, emitted
  beside `change-opened` when the publication carried a `DraftReason`. The four
  reason fields are the record, and there is no second copy of them anywhere.
- `draft-lifted` — `{url, id}`, emitted when `ready_for_review` succeeded. It carries
  no reason: the reason is on the `change-drafted` it answers, and the publication
  that lifts a draft is one that never held it.

**A host says which checks it requires before a merge into a branch, and how much
of itself that answer covers.** Which checks a repository requires is a setting on
that repository, and a consumer that sequences its own work behind another
repository's merge path kept a copy of that list — which drifted the day a sibling
renamed a check, and cost a full gate to learn. This crate already read the list to
wait on it; it did not report it. `onevcs repos --audit-gates` names it per identity
now, and the read is on the seam, so a supplied host answers it the way it answers
everything else.

```rust
pub trait RemoteHost {                       // the methods above, and one more, defaulted:
    fn required_checks_on(&self, base: &str) -> Result<RequiredChecks>;
}
pub struct RequiredChecks { pub checks: BTreeSet<String>,
                            pub unconsulted: BTreeMap<ProtectionSource, String> }
impl RequiredChecks { pub fn complete(&self) -> bool; }       // unconsulted is empty
pub enum ProtectionSource { Rulesets, BranchProtection }     // rulesets|branch-protection
```

It is defaulted, to the refusal this crate reserves for a seam with no body, for the
reason `merged_at`, `ready_for_review`, and `is_draft` are: an implementation written
against the earlier surface still compiles, and a host that was never taught to
answer has not said the repository requires nothing.

The answer says which protection source it could not consult, and that is the whole
of its shape. A host protects a branch from more than one source — GitHub from its
rulesets and from classic branch protection — and a credential may read one and be
refused the other: a fine-grained token reads rulesets on every repository and
classic protection on none. "This source found nothing" and "this merge path
requires nothing" are opposite facts, and only the second is safe to act on, so an
answer with a source in `unconsulted` is incomplete and an empty one is *unknown*
rather than none. A host that could read no source at all refuses rather than
answers, for the reason `change_checks` may not answer with an empty source list.

`GitHub` reads the rulesets first, and their refusal is the whole read's — every
credential that can see the repository can read them. Classic protection is read
second, and its refusal is recorded beside what the rulesets did say rather than
raised over it; `Branch not protected` is an answer from that source, not a refusal.
The audit renders the five states apart — the names from both sources, `none
required` only when both were read and both name nothing, the names marked
`incomplete` with the unconsulted source and its reason, `unknown` when the sources
that answered name nothing and one did not answer, and `unreadable` with the host's
refusal — and a consumer deleting its own cached list reads the first two as answers
and the last three as not having been told.

**A session can open its own change request as a draft it holds, describe it after
it exists, and lift the draft as a verb.** A change request's description is the one
artifact a human reviewer reads, and it was written by a drafter that saw only the
task and the diff: evidence the worker produced — a CI run it triggered, a comment a
bot posted, a demonstration change it put up — never reached it, because nothing could
open a change request before the worker was gone and nothing could edit one
afterwards. This amendment is the half of that the version-control layer owns. Every
call here is a thin one over the host, addressed at **the session's own change
request** — the one open from its branch into its base — so no caller ever names a
URL, and each is recorded on the session's own event stream in the `review` phase.

```rust
// onevcs::publish, exported from the crate root. The one draft concept, with two
// reasons: the earlier struct's four fields become the `awaiting-release` variant,
// unchanged in meaning, and `held` is new.
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DraftReason {
    AwaitingRelease { awaiting: String, target: TargetName, reference: String, because: String },
    Held { because: String },
}
impl DraftReason { pub fn checked(&self) -> Result<()>; }   // every field renders on one line

// PublishRequest.draft and ChangeSpec.draft keep their names and become
// Option<DraftReason> over the enum. PublishOutcome::ChangeDraft(Url) is unchanged.

pub struct ChangeDescription { pub title: Option<Subject>, pub body: String }   // what a caller writes
pub struct Description { pub title: String, pub body: String }                    // what a host answers
pub struct SessionChange { pub url: Url, pub id: ChangeId, pub base: String,
                           pub draft: bool, pub title: String, pub body: String }

pub fn session_change(providers: &Providers<'_>, token: &SessionToken) -> Result<Option<SessionChange>>;
pub fn describe_change(providers: &Providers<'_>, token: &SessionToken, description: &ChangeDescription) -> Result<SessionChange>;
pub fn ready_change(providers: &Providers<'_>, token: &SessionToken) -> Result<SessionChange>;

pub trait RemoteHost {   // every existing method unchanged, plus two, both defaulted to Error::NotImplemented
    fn describe_change(&self, cr: &ChangeRequest, title: Option<&str>, body: &str) -> Result<()>;  // GitHub: gh pr edit ID --body-file … [--title …]
    fn change_description(&self, cr: &ChangeRequest) -> Result<Description>;                      // GitHub: gh pr view ID --json title,body
}
```

`session_change`, `describe_change` and `ready_change` address the change request
`publish` would open or adopt for that same session — the branch `publish` pushes,
into the base `publish` resolves for it, stacked or not — resolved through one
computation, so no session can have `publish` and a `change` verb naming two different
change requests; on a stacked session `change show` therefore answers the change
request the stack publishes onto, and its `base` is that resolved base.
`session_change` answers `None` when the host holds no open change request from the
session's branch into that base, and never invents one. A session whose branch was
retired after it landed resolves that base from the landing it recorded — the base
its change request was opened against — rather than from the retired branch, so
`session_change` answers it exactly as before the retirement, and a branch missing
with no recorded landing or retirement on a proof is still refused. `describe_change` refuses a
session with no change request rather than opening one; `ready_change` on a change
request that is not a draft is a no-op that reports the change as it stands. A `title`
handed to `describe_change` is a `Subject` and is held to the repository's own
`commit-msg` hook exactly as a publication's is — it is the squash subject a
`change-auto` merge lands under. `DraftReason::Held` is refused by name under
`local-direct`, as `AwaitingRelease` already is: a draft is a state of a change
request, and that policy opens none.

```
onevcs publish TOKEN [--policy P] [--title T] [--body TEXT | --body-file PATH] [--draft [--draft-reason TEXT]]
onevcs change show TOKEN [--json]
onevcs change describe TOKEN (--body TEXT | --body-file PATH) [--title T] [--json]
onevcs change ready TOKEN [--json]
```

Each verb is a rendering of the library call beside it and no second reader of the
store: `change show` renders `session_change` (`--json` prints the `SessionChange`
fields; a session with no change request prints one line saying so and exits 0),
`change describe` renders `describe_change` and prints the change as it stands after
the write, `change ready` renders `ready_change`, and `publish --draft` renders
`publish` with a `Held` reason.

`onevcs publish` takes a draft as `--draft`, with `--draft-reason` beside it.
The first composes `DraftReason::Held`; the second is its one line and defaults to a
sentence saying the session that opened the change request is holding it as a draft
while its work is still being made, and without `--draft` it is refused by name. The
`--body` / `--body-file` pair is refused together exactly as `publish` already refuses
it. `change ready` uses the existing `RemoteHost::ready_for_review` and emits the
existing `draft-lifted`.

Two sentences of the draft amendment above are superseded, and are marked there. *"The
command line takes no draft"* is replaced by `--draft`, because the worker that opens
a draft to keep working in is a person or an agent at a command line rather than a
caller composing a release pin; the release-awaiting kind stays the library's for the
reason the earlier text gives. *"There is no separate verb for lifting"* is replaced by
`change ready`, because a session holding its own draft has to be able to lift it
without publishing — the publication that lifts a release-awaiting draft is a landing,
and a held draft's lift is not.

**The session's own record.** A publication that ends in `ChangeDraft` under a `Held`
reason leaves the session record `state: open` — the session is still being worked
in, its worktree is still the dispatch's, and `session close` is what closes it. Every
other successful publication closes the record as it always did, a draft held for a
release included, where the next worker opens a session of its own. This matters
because the run-root reclamation keeps a run root only while an open record names it:
a draft publication that closed the record would let the next sibling `session open`
reap the worktree the worker is committing in.

**What republishing does.** A `publish` — with or without `--draft` — of a session
whose change request is already open pushes the branch and adopts that change
request; it never opens a second one. `publish --draft` over a change request the host
holds as a draft records `change-drafted` again and ends `ChangeDraft`; over one open
for review it is refused as today, spelled per variant. A `publish` carrying no reason
over a held draft lifts it and lands under the policy, exactly as it lifts a
release-awaiting draft today. *(Superseded by the draft-lifecycle amendment below: that
publication records the adopted draft as awaiting its checks and follows the lifecycle's
table rather than lifting it on the spot — so a worker's own draft on a `change-open`
identity whose approvals are required stays a draft when green. Under `drafts: {disabled:
true}` it lifts at once, as stated here.)*

**Where the reason lives.** As today: the publication record and nowhere in the
change request's body. `change describe` is the one path that writes a body after the
change request exists, and it writes exactly the caller's bytes.

`onevcs status` names the session's change request, says whether the host holds it
as a draft and — when this host's own record holds a reason — under which kind, and
names the last `change-described` on the stream; its landing decision is untouched,
because a draft is not a landing. The rule above is a property of the session rather
than of four operations: `onevcs status`, asked of a session token or of a branch a
session record holds, names the same change request `change show` answers for that
session — the one `publish` would open or adopt, into the base `publish` resolves —
and never one derived a second way. Asked of a change request URL or of a commit,
references that name no session, it keeps its own derivation.

Event kinds added: `change-described`.

It belongs to the `review` phase, beside the two the draft amendment added.

- `change-drafted` — gains a `kind` field, `awaiting-release` or `held`. The
  `awaiting-release` payload is the earlier `{url, id, base, awaiting, target,
  reference, because}` plus `kind`; the `held` payload is `{url, id, base, kind,
  because}`.
- `change-described` — `{url, id, base, title, artifact}`, where `title` is present
  only when the description replaced it and `artifact` is the id the body was stored
  under, so `onevcs artifact cat ID` reads back exactly what was written. The body is
  not inlined: it is prose of unbounded size, and the stream bounds payload text.
- `draft-lifted` — unchanged, emitted by `change ready` and by a publication that
  carries no reason.

The `onevcs-testing` hosts implement the two new methods and record what was
described, so a consumer's journeys can drive a whole closeout against them.

**A pool of warm worktree slots, per identity, per host.** Some languages build large
outputs — a Rust `target/`, a `node_modules/`, a `.venv/` — and a session that cuts a
fresh worktree builds them from nothing and deletes gigabytes on close; every node of a
run pays that, and the disk wears for it. So an identity may keep a **pool** of warm
worktree slots, database-pool style: a `session open` takes an idle slot when one
exists, cuts one when the pool is under its size, overflows into a disposable run root
under `runs/` exactly as today, or is refused with a typed error; a `session close` on
a slot **returns** it — detached onto the base, reset, cleaned of untracked files but
**not** of ignored ones — instead of removing it, so the next session on that slot
finds the build output still there. The pool is lazy: a slot is cut when a session
needs one, so an identity that only ever has one concurrent task only ever has one.
Sizing is the host's, per identity, because each host can afford a different amount of
concurrent disk. Nothing about nodes or queues enters the library; it stays generally
useful standalone.

**Pooling is off until a host writes `$ONEVCS_HOME/workspaces.yml`**, a separate file
beside `rules.yml` and `releases.yml`, so an older `onevcs` sharing the host reads a
byte-identical registry and rules file and every existing host opens and closes
sessions exactly as before. Absent, every value is the shipped default. It declares
`version: 1`; a lower version is refused by number and a higher one is read as this
shape. It is matched on the rules file's own `RuleMatch`, first match wins; every rule
field is optional and falls to `default:`, which falls to the shipped default.

```yaml
version: 1
default:
  pool: 0               # non-negative integer; 0 = pooling off, every session fresh
  overflow: unlimited   # `unlimited` or a non-negative integer; sessions admitted past the pool
  delete: []            # worktree-relative paths deleted on every return (state that would leak)
  # maintain: {command: ["scripts/maintain-slot.sh", "--flag"], timeout: 30m}   # what maintenance is
rules:
  - match: {host: github.com, owner: nickderobertis, name: onevcs}
    pool: 2
    overflow: 4
    delete: [".logs/"]
    maintain: {command: ["scripts/maintain-slot.sh", "--flag"], timeout: 30m}
```

The shipped default is `pool: 0`, `overflow: unlimited`, `delete: []` and no
`maintain` — today's behaviour exactly. `pool: 0` with `overflow: 0` admits nothing and
is refused where the document loads, and again at open when the resolved combination is
that (`--pool 0 --overflow 0`, say), naming the identity and where each value came from.
A `delete` entry is a relative path inside the worktree; an absolute or escaping (`..`)
entry is refused at load. `maintain.command` is a non-empty argv list spawned with no
shell — `&&` and pipes are passed through literally, so a host that wants composition
writes a script and names it — read into a `MaintenanceCommand` whose `program` is the
first element and whose `args` are the rest, so a rule that holds no command at all is
unrepresentable rather than refused later: an empty sequence — and a first element
that is the empty string, which names nothing to spawn either — is refused where the
document deserializes, naming the key, and serializing writes the same sequence back.
`timeout` is a `Span`, default `30m`. What the
maintain verb *does* is the next amendment's; this one declares the configuration it
reads and the stored shape it fills.

Resolution is per open, highest wins: `--pool` / `--overflow` on `session open`, then
`ONEVCS_POOL` / `ONEVCS_OVERFLOW` in the environment, then the matching rule, then
`default:`, then the shipped value. `--pool 0` places that one session fresh under
`runs/` and it **still counts against `overflow`** — the cap is about disk, and a
session that opted out of reuse still spends it; opting out of the cap is `--overflow
unlimited` on that open. **Surplus shedding measures against the file's pool alone** —
the matching rule, else `default:`, else the shipped `0` — and never against a
per-process override: neither `--pool` on the open nor `ONEVCS_POOL` in the
environment removes a slot, because a node override reaching a dispatch as an exported
variable would otherwise take the warm pool down every time one was handed out. `--pool`
and `ONEVCS_POOL` govern only where *this* session is placed (`0` fresh under `runs/`,
`N` may cut a slot while fewer than `N` exist for the identity); `--overflow` and
`ONEVCS_OVERFLOW` govern only this open's admission. A slot is removed only by shedding
against the file's pool at an open, or by `pool prune`, and never one holding a retained
branch.

**`Span` is the one duration grammar of this crate's documents**: one or more digits
then exactly one unit letter, `s`, `m`, `h` or `d` — `7d`, `36h`, `90m`, `600s` — no
spaces, no combination, no fraction, no sign, and no zero in any spelling (`0s`, `00m`).
It is exported because a consumer parses its own schedule file's `every:` through it.
`Bound` is `unlimited` or a non-negative integer, spelled that way in a document, on
`--overflow`, and in JSON (the string `"unlimited"` or the number).

```rust
pub struct Span { .. }                              // FromStr, Display (as written), serde as that string
impl Span { pub fn as_duration(&self) -> Duration; }
pub enum Bound { Unlimited, Bounded(u32) }          // serde/FromStr/Display: `unlimited` | integer

pub struct WorkspacesFile { pub version: u32, pub default: WorkspaceDefault,
                            pub rules: Vec<WorkspaceRule> }
pub struct WorkspaceDefault { pub pool: u32, pub overflow: Bound, pub delete: Vec<PathBuf>,
                              pub maintain: Option<Maintenance> }
pub struct WorkspaceRule { pub r#match: rules::RuleMatch, pub pool: Option<u32>,
                           pub overflow: Option<Bound>, pub delete: Option<Vec<PathBuf>>,
                           pub maintain: Option<Maintenance> }
pub struct Maintenance { pub command: MaintenanceCommand, pub timeout: Span }  // no shell; 30m
pub struct MaintenanceCommand { pub program: String, pub args: Vec<String> }
    // serde: the document's non-empty sequence — first element the program, the rest
    // its arguments — refused empty where it deserializes, written back as it was read

pub struct SessionRequest { /* repo, branch, base, execution_checkout as today, plus: */
    pub pool: Option<u32>, pub overflow: Option<Bound> }
Error::PoolExhausted { reason: String }         // `session open` exits 4; reason names the
    // identity, pool (size, created, idle, in use, maintaining) and overflow (bound, in use)
    // with the source of each limit, and every holder: token, branch, worktree, owner pid,
    // liveness — the way `close`'s occupancy refusal names processes.
pub fn workspace_capacity(request: &SessionRequest) -> Result<WorkspaceCapacity>;
pub struct WorkspaceCapacity { pub identity: String, pub pool: u32, pub slots: u32,
    pub idle: u32, pub in_use: u32, pub maintaining: u32, pub overflow: Bound,
    pub overflow_in_use: u32, pub admits: Bound,   // how many more opens the identity admits now
    pub admitted: bool,                            // whether *this* request would be placed now
    pub ineligible: Vec<IneligibleSlot> }          // every slot nobody is in that `idle` does not count
pub struct IneligibleSlot { pub number: u32, pub reason: Ineligibility }
pub enum Ineligibility { OtherLender { execution_checkout: PathBuf },   // tagged `kind`
    HeldByProcess { pids: Vec<u32> }, Broken { detail: String }, NoLender { detail: String } }
pub fn pool_status(repo: &str) -> Result<PoolStatus>;
pub struct PoolStatus { pub capacity: WorkspaceCapacity, pub slots: Vec<SlotStatus>, pub maintenance: MaintenanceSource }
pub struct SlotStatus { pub number: u32, pub path: PathBuf, pub execution_checkout: PathBuf,
    pub state: SlotState, pub last_maintained: Option<String>,   // RFC3339
    pub last_outcome: Option<MaintenanceOutcome> }
pub enum SlotState { Idle, InUse { session: SessionToken },
    Maintaining { pid: u32, since: String }, Broken { reason: String } }   // tagged `state`
pub enum MaintenanceOutcome { Succeeded, Failed { exit: Option<i32> }, TimedOut }
pub fn pool_prune(repo: &str) -> Result<PruneReport>;
pub struct PruneReport { pub removed: Vec<u32>, pub kept: Vec<(u32, String)> }  // number, why kept
pub fn first_matching(criteria: &[RuleMatch], repo: &str) -> Result<Option<usize>>;
    // the index of the first criteria entry matching `repo`, by exactly the matcher the
    // rules and releases files use, resolved through the registry as `session_holders` is
```

`Error` gains `PoolExhausted`; it is `#[non_exhaustive]`, which is what makes that
additive. **`session open` exits 4 on it** — its own code beside the three the approved
text fixes for `publish` and the `70` this repository fixes for a seam with no body,
because a caller that queues on it has to tell "come back later" from "this request
was wrong" by `$?` alone. It is never a publication failure, so `FailureKind` — the
vocabulary fixed across the three libraries that route a publication's outcome — gains
no kind and reports one as `Invalid` should one ever reach it. `SessionRequest` gains
two optional fields, which cargo-semver-checks reads as a minor bump on a pre-1.0
crate; the implementations in `onevcs-testing` ignore them, because a provider that
keeps no run roots has nothing to place on.

`workspace_capacity` is **advisory and `open` is authoritative**: it reads the same
records `open` reads, applies the request's overrides over the same layering, and
answers `admitted: true` for a request whose pinned `branch` an open session of the
identity already holds (that open resumes in place and places nothing — exactly one
open session on that branch, from the request's execution checkout, against the base
the open resolves, whose run root nothing holds exclusively). Every other count is **the request's**, judged slot by slot with
the test placement takes a slot on: `idle` counts only the idle slots bound to the
request's execution checkout that no live process is still working inside, and every
other slot nobody is in is listed in `ineligible` with its `reason`, tagged `kind`:

- `{"kind": "other-lender", "execution_checkout": "/abs"}` — bound to another checkout;
- `{"kind": "held-by-process", "pids": [N]}` — its last session was never returned and
  live processes are still working inside it;
- `{"kind": "broken", "detail": "…"}` — broken, and bound to this checkout;
- `{"kind": "no-lender", "detail": "…"}` — broken, and neither its record nor its clone
  names a lender.

So `slots` is always `idle + in_use + maintaining` plus the length of `ineligible`. The
first two are never taken by this request, and `admits` and `admitted` do not count
them; the last two are recreated in place by the open that takes them, so `admits` and
`admitted` still do. `ineligible` is omitted from the JSON when it is empty. Whenever
`admitted` is true the open is placed, and whenever it is false the open is refused.
`pool status` renders `pool_status` (`--json` prints the type; the lender and the
maintenance fields are shown per slot, and each `ineligible` slot is printed with its
reason, judged for the identity's default execution checkout); `pool prune` renders
`pool_prune`, and removes every idle slot whose clone holds no retained branch, keeping
every idle slot whose clone does — naming the slot, the branch and that reason.

```
onevcs session open REPO [--branch B] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--sealed-root DIR] [--from-bundle PATH]
onevcs pool status REPO [--json] | pool prune REPO [--json]
```

**The stored shape.** A slot is structurally a run root that survives `close`, under
`<identity dir>/pool/<n>/` with `clone` (its own `--shared --no-checkout` clone; never
several slots on one clone, for the per-clone lock reason the session module gives),
`worktree`, and `slot.json`:

```json
{"version": 1, "number": 1, "identity": "<key>", "execution_checkout": "/abs/lender",
 "created": "<RFC3339>",
 "maintaining": null,
 "last_maintained": null, "last_outcome": null}
```

`maintaining` is `null` or `{"pid": N, "started": <ProcessStart>, "since": "<RFC3339>"}`
— the claim the maintain verb writes, **declared and read here and first written by
that verb**. `last_maintained` is `null` or RFC3339; `last_outcome` is `null` or one of
`"succeeded"`, `{"failed": {"exit": N|null}}`, `"timed-out"`. The session record gains
`slot: Option<u32>` (serde default; the record version stays 3); a slot session's
`run_root` is the slot directory, so the occupancy lease, the process census, the
dirty-tree preservation, the hand-back and the stray-work refusal all work unchanged.

**A slot is idle iff** no session record in state `open` names it (its `run_root` is
the slot directory) **and** `maintaining` is `null` or names a process that is no longer
running — a claim's owner *is* the process running the command, so a gone owner is a
void claim, cleared by the next reader. That is the same record-based proof the run-root
reclamation uses, and deliberately no second liveness test: an open record whose owner
exited holds its slot until `session close` or `onevcs sweep` forgets it.

**Placement on `open`**, in order, never waiting: a resumable open session for the
pinned branch is resumed in place as today; else, while more slots exist than the file's
`pool`, the highest-numbered idle slot is removed (one retaining a branch is kept); else
an idle slot **whose lender is the request's execution checkout** — preferring, for a
pinned branch, the slot its most recent closed session of this identity used; else, when
fewer than `pool` slots exist, a new slot at the lowest free number; else, when the
identity's open sessions under `runs/` are below `overflow`, a run root under `runs/`
exactly as today; else `PoolExhausted`. A slot bound to another lender is never a
candidate: re-pointing alternates is refused because a branch the hand-back could not
copy may reference objects only the old lender holds, so an identity with several
execution checkouts spends its pool one slot per lender. A slot found broken — clone or
worktree missing or not a repository, `slot.json` unreadable — is recreated in place
rather than refused, and reported `Broken` by `pool status` until then. Only what is
broken is rebuilt: a clone that is still a repository is kept with every ref it retains
— an unreadable record is rewritten beside it and a lost worktree is cut again from it —
and only a clone that is itself unusable is removed, there being nothing it can be asked
to retain. Taking a warm
slot carries origin's refs in from the lender and then swaps the branch **in place** in
the existing worktree: a fresh cut is `checkout -b` onto the integrated base, and a
continued branch is brought in and integrated exactly as a new worktree's would be.

**Return on `close`** of a slot session: everything `close` does today up to and
instead of the worktree removal — the occupancy refusal, the dirty-tree preservation,
the hand-back, the stray-work refusal — then detach onto the base, hard reset, clean
untracked files and directories without touching ignored paths, delete every `delete`
path (absent ones ignored), delete the session's branch ref from the slot's clone
**only when the hand-back copied it** (a branch the checkout would not take stays in
the slot clone, is reported `retained`, and stays on every locating verb's list through
the record that names it), and close the record. A record that closed on a slot
describes a tree a later session owns: nothing reads the slot's worktree as that closed
session's. A publication closes the record and leaves the return to `session close`;
a slot taken in that state is returned on the closed session's behalf first, through
those same steps, and a stray-work refusal there is that session's. The run-root
reclamation walks `runs/` alone and `onevcs sweep` names the pool beside the run roots
as outside its verb, with `pool status` and `pool prune` as its owners. Lowering `pool`
prunes nothing eagerly.

Event kinds added: none.

Two existing kinds gain a field. `session-opened` gains an additive `placement` —
`{"kind": "slot", "slot": N, "created": bool}` or `{"kind": "run-root"}`, on every
implementation — and `session-closed` gains `returned: {"slot": N}` on a slot return.

**Maintaining the pool.** A warm slot can accumulate output indefinitely, which
would turn the disk-wear fix into a disk-space problem. So the one imperative maintenance verb runs the
identity's `maintain.command` in each **idle** slot's worktree under the identity's
`timeout`, and records on the slot that it ran. **`onevcs` holds no schedule** and
keeps no state beyond the slot record: *when* to maintain is the caller's — a driver's
idle branch, a cron, a person — and the verb is idempotent and cheap when nothing
qualifies, so all three can call it and never run a slot twice.

```rust
pub fn pool_maintain(scope: Scope, older_than: Option<Span>) -> Result<MaintainReport>;
    // Scope::All = every registered identity; Scope::Repo(repo) = one, in any spelling
    // `session_holders` takes. `older_than` skips a slot maintained within that span;
    // absent, every idle slot is due; a slot never maintained is always due.
pub struct MaintainReport { pub identities: Vec<IdentityMaintenance> }
pub struct IdentityMaintenance { pub identity: String, pub outcome: IdentityOutcome }
pub enum IdentityOutcome {
    NoMaintainCommand,               // the resolved policy names no `maintain`
    MaintenanceUnreadable { reason: String }, // unreadable declaration blocks fallback
    NoSlots,                         // nothing has cut a slot for this identity
    Claimed { by_pid: u32 },         // another maintain holds this identity right now
    Slots(Vec<SlotMaintenance>) }
pub struct SlotMaintenance { pub number: u32, pub outcome: SlotOutcome }
pub enum SlotOutcome {
    NotDue { last_maintained: String },
    InUse { session: SessionToken },
    Unavailable { holder: String },   // busy, not broken: a live claim, an occupancy it
                                      // could not take, or a process working inside it
    Broken { reason: String },        // an unusable clone, worktree or record
    Ran { outcome: MaintenanceOutcome, duration_ms: u64, log: Option<ArtifactId>, disk: Option<SlotDisk> } }
```

```
onevcs pool maintain [REPO] [--older-than SPAN] [--json]
```

`MaintenanceOutcome` is the type the pool amendment declares. `IdentityOutcome` and
`SlotOutcome` serialize externally tagged in kebab case, the way `MaintenanceOutcome`
does: `"no-slots"`, `{"claimed": {"by_pid": N}}`, `{"slots": [...]}`; `{"not-due":
{"last_maintained": "<RFC3339>"}}`, `{"unavailable": {"holder": "<what holds it>"}}`,
`{"broken": {"reason": "<what is wrong with it>"}}`, `{"ran": {"outcome": "succeeded",
"duration_ms": N, "log": "<id>"}}`. Exit codes:
**`0`** when nothing ran or every command succeeded;
**`1`** when any ran command failed or timed out (the report says which);
**`2`** for an invalid request — a `REPO` nothing resolves, a malformed `SPAN`. The human report
follows `sweep`'s shape: what it did, then per identity what it kept and why.

**How one identity is maintained.** Take the identity's maintenance lock — an
exclusive, non-blocking take keyed on the identity, the way run-root occupancy is
keyed; held by another process, the outcome is `Claimed` naming the holder's pid and
nothing else is touched. Shed surplus idle slots exactly as `open` does. Then for each
slot in number order, with its state read *then* rather than at the survey: skip one
in use (an open record names it, `InUse`), one not due, one broken, and one something
else has right now — a claim naming a live process this run did not write, an
occupancy it could not take, or a process working inside a slot the last session left
unreturned — which is `Unavailable` naming that holder rather than `Broken`, because a
busy slot is healthy and a later pass finds it clear, while `Broken` is an unusable
clone, worktree or record that waiting does not mend; otherwise **claim it** — write
`maintaining` with this process's `pid`, `started` and `since` — run `command` with the
slot's worktree as working directory, no shell, this process's environment, stdout and
stderr captured as one artifact, bounded by `timeout` with the process tree ended on
expiry; then write `last_maintained` (now) and `last_outcome` (`succeeded` / `failed
{exit}` / `timed-out`), clear the claim, and only then move to the next slot. A crash
mid-command leaves a claim naming a dead process, which the idle proof already reads
as void. **`last_maintained` records the attempt**: a failing or timed-out command is
not retried until `older_than` has elapsed again, and `pool status` shows
`last_outcome` beside it.

**At most one slot per identity at a time**, so maintenance never removes more than
one slot from service — and that is what keeps the placement order true: an `open`
that finds an idle slot claimed takes another, or falls through to create or overflow,
rather than waiting, because the claim is written under the placement lock and the
placement lock is never held across a command.

The captured output is an artifact `onevcs artifact cat` reads back, named by the
report, so nothing new is written to a stream.

Event kinds added: none.

**oneharness history is retained.** Run journals point into oneharness's history
store. `onevcs` never removes anything under that store: sweeps, reclamation, and
worktree reaping included. Its files remain until an explicit
`oneharness history clear --yes`.

**`onevcs sweep` reports in a machine-readable form, and every family it names is
swept or owned.** The verb takes `--format text|json`, defaulting to `text`, so every
caller that says nothing sees what it saw. Under `json` it writes **one JSON object**
to stdout: the same report the text form renders, serialized from the same value, so
the two cannot disagree. The field names are the contract, and a consumer reads them
by name:

```
onevcs sweep [--dry-run] [--min-age-hours HOURS] [--format text|json]
```

```json
{"schema_version": 1,
 "verb": "onevcs sweep",
 "dry_run": false,
 "min_age_hours": 4.0,
 "root": "/home/me/.onevcs/workspaces",
 "examined": [
   {"family": "publications", "path": "/home/me/.onevcs/workspaces/publications",
    "roots": 3, "unreadable": []},
   {"family": "recoveries", "path": "/home/me/.onevcs/workspaces/recoveries",
    "roots": null, "unreadable": []}],
 "not_examined": [
   {"family": "lifecycle-runs", "path": "/home/me/.onevcs/workspaces/<identity>/runs",
    "reason": "the per-run lifecycle clone root, which `onevcs session open` keeps as a bounded recovery history so a dead run's branch stays reachable; this verb reaps nothing in it as a workspace, and removes a run root only with a branch the finished-branches family retires",
    "owner": "`onevcs recoverable --repo project` names the branch each retained run left and the verb that lands or discards it; the next `onevcs session open` of this repository reclaims a run root once nothing holds it"},
   {"family": "pool", "path": "/home/me/.onevcs/workspaces/<identity>/pool",
    "reason": "the pool of warm slots a session of this repository may be placed on next; this verb removes no slot, and returns one only where the finished-branches family retires a branch it held",
    "owner": "`onevcs pool status project` reads the slots; `onevcs pool prune project` empties the idle ones"},
   {"family": "preserved-branches", "path": "/home/me/src/project",
    "reason": "the unpublished branches sessions of this repository left behind — handed back into this checkout, or still only in a run clone under runs/ — each of which holds its run root from reclamation; this verb lands and discards none of them",
    "owner": "`onevcs recoverable --repo project` names each one and the verb that lands or discards it"}],
 "reclaimed": [{"path": "/home/me/.onevcs/workspaces/publications/feature-x-1a2b-3c4d-1",
                "bytes": 12345, "processes": [4242]}],
 "retained": [{"path": "/home/me/.onevcs/workspaces/publications/feature-y-1a2b-3c4e-1",
               "why": "a live session holds its occupancy lease; nothing was removed and nothing was terminated"}],
 "session_records": [{"path": "/home/me/.onevcs/sessions/s-abc.json", "session": "s-abc",
                      "branch": "feature/z", "why": "forgotten"}],
 "finished_branches": {"dry_run": false, "examined": [
   {"class": "retirable", "reason": null, "cause": null, "identity": "github.com/acme/project",
    "branch": "feature/done", "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c", "base": "main",
    "proof": {"kind": "content-identical", "base_commit": "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d"},
    "content_free_commits": [], "superseded_by": null, "differing_paths": [],
    "holders": [{"kind": "checkout", "location": "/home/me/src/project"}],
    "outcome": "retired", "deleted": [{"kind": "checkout", "location": "/home/me/src/project"}],
    "failed": [], "slots_returned": [], "run_roots_removed": [], "sessions_closed": []}]},
 "totals": {"examined_roots": 3, "reclaimed": 1, "reclaimed_bytes": 12345, "retained": 1}}
```

`schema_version` is `1`, and moves when a field is renamed or removed, never when one
is added. `verb` names the tool, so a caller composing this report with another
sweep's can tell them apart. `min_age_hours` is the floor the run used, as a number.
`examined[].roots` is `null` for a family nothing has cut a run root under yet (the
text form's *nothing has cut a run root at … yet*), and `unreadable` lists the entries
of it the listing would not name. `reclaimed[].processes` is the pids of the
processes that were working inside the workspace, and `dry_run` says whether they
were signalled or would have been — a rehearsal signals nothing. `retained[].why` and
`session_records[].why` are the sentences the text form prints; `session_records[]`
names each spent record by its token and the branch its session worked on. `totals`
is what a consumer counts without walking the sections.

**Every family the report names is either examined by this verb, or carries a
non-empty `owner` naming the verb or the concrete operator action that reaches it.**
`family` is a stable lowercase-hyphenated word a consumer switches on; `reason` and
`owner` are prose it prints. The families examined are `publications` and
`recoveries`. The families this verb never examines and always owns — one entry per
identity that has a directory under the root — are `lifecycle-runs`
(`<identity>/runs`, reached by `onevcs recoverable` and the identity's next `session
open`), `pool` (`<identity>/pool`, reached by `pool status` and `pool prune`), and
`preserved-branches` (the identity's registered checkout, where a hand-back puts
them, reached by `onevcs recoverable`). Three more can appear, each owned by whoever
can reach it: `stray`, for an entry under the root that is not onevcs state; `root`,
when an entry of the root itself could not be read; and an examined family's own
name, when it is there and cannot be listed. The text form's `Families not examined:`
section prints the same entries — each one's path and reason on one line, and
`<family>, reached by <owner>` indented on the next — and nothing else in the text
form moved.

Event kinds added: none.

### A branch is put on its origin without being published, so a host can be shut down

A host with running work has to be able to stop. `onepipeline shutdown` interrupts
every live dispatch and asks it to commit what it has — and the commits it just asked
for then sit on branches in run clones on a machine that is about to go away. Asking a
worker to commit is half an answer; the commit has to reach somewhere that outlives the
host. This is the other half, and it is deliberately **weaker than publishing**: the
work is to be *kept*, not merged, and a branch that quietly acquired a change request
or a merge-path verdict nobody asked for would be a worse outcome than losing it.

```rust
pub struct PreserveRequest { pub repo: String, pub branch: String }

pub enum Preservation {
    /// The branch was pushed; the remote now carries `commit` under that name.
    Pushed,
    /// The origin already had the branch at this commit. Nothing was pushed.
    AlreadyOnOrigin,
    /// The identity has no origin to push to. Nothing was attempted.
    NoRemote,
}

pub struct Preserved {
    pub identity: String,
    pub branch: String,
    /// The checkout, run clone or session worktree the branch was pushed from.
    pub from: PathBuf,
    /// The origin URL it went to, and `None` only for `NoRemote`.
    pub remote: Option<String>,
    /// The commit the branch stands at, for every outcome: the one that was
    /// pushed, the one the origin already carried, or — for `NoRemote` — the one
    /// nothing outside this host carries.
    pub commit: Option<String>,
    pub outcome: Preservation,
}

/// The library form of `onevcs preserve`.
pub fn preserve(request: &PreserveRequest) -> Result<Preserved>;

/// The library form of `onevcs recoverable`, which today has no library form at
/// all: `vcs::collect` is private and `Recoverable` and `Scope` are already
/// exported, so this publishes the enumeration beside the row type it answers in.
pub fn recoverable(scope: &Scope) -> Result<Vec<Recoverable>>;
```

`preserve` takes **no `Providers`**, deliberately. Adding a method to the public `Vcs`
trait would break every outside implementor of it, and this reaches git and nothing
else — no host, no change request — so it sits beside `workspace_capacity` and
`pool_maintain`, which are free functions for the same reason.

**What it does, exactly.** It locates the branch through the one search `recover`,
`publish-branch` and `status` locate a branch through, **run clones included**, so a
branch a live dispatch committed to a moment ago is found. It resolves the identity
from `--repo` exactly as `publish-branch --repo` reads it: an identity key, a
registered alias, an origin URL, or a path. It pushes `refs/heads/<branch>` to
`origin` from the location that holds it — a run clone's `origin` is the identity's own
origin URL, so `origin` there is the real origin and not the lender — and a location
with no `origin` remote is `NoRemote`. Never `--force`, never `--force-with-lease`: a
non-fast-forward push is a refusal to report, never a history to replace.

**The commit is read before the origin is looked for, so every outcome names it** —
`NoRemote` most of all, since that is the one commit nothing outside this host carries
and a shutdown report that did not name it would say a branch is at risk without saying
which work is. Which outcome an answer is, a caller reads from `outcome` and never from
which fields are filled.

It passes **`--no-verify`**. The repository's own `pre-push` hook is what verifies a
*publication* for a local identity — it is the merge path — and a preservation is
explicitly not one. A preserving push that ran it would block for as long as that
repository's whole gate takes, on a host that is shutting down, and would refuse the
very branch it is there to save: the branch a shutdown exists to preserve is the one a
worker was interrupted in the middle of, whose tree does not pass the gate yet.
Preserving only the work that was already fine would drop the work that most needed
keeping. This is the one push in this crate that skips the hook, and the code says so
where the flag is passed.

It touches no base branch, opens no change request, writes no provenance marker and
no attestation, and clears nothing: a branch carrying an unattested incomplete-step
marker is preserved exactly as it is and still needs `recover` afterwards. A branch the
origin already carries at the same commit is `AlreadyOnOrigin` and nothing is pushed. A
refusal — non-fast-forward, credentials, a local-path origin that declines the ref — is
`Err`, naming the identity, the branch and git's own per-ref summary, so a caller
pushing many branches reports that one and carries on.

**An identity whose origin is a local path** is pushed to exactly as any other is: git
pushes to a path remote, and a non-bare target that declines the branch it has checked
out answers a refusal this reports. `local-direct` is a *publication policy* and says
nothing about whether an identity has an origin — a `local-direct` identity over a
`github.com` origin is ordinary — so the policy is never consulted here. What decides is
whether there is an origin at all.

**The verb.** `onevcs preserve <BRANCH> --repo <REPO>`, the command-line form of the
seam, reporting what it did as this crate's other verbs report and exiting non-zero
only on the refusal — all three outcomes are exit `0`, because "this identity has no
origin" is an answer a shutdown acts on rather than a failure of the command.

```
onevcs preserve BRANCH --repo REPO
```

Event kinds added: `branch-preserved`.

- `branch-preserved` — `{branch, identity, remote, commit, outcome}`, where `outcome`
  is `pushed`, `already-on-origin`, or `no-remote`. **All five fields are carried for
  every outcome**: `commit` is the branch's tip as the verb read it — pushed, already
  there, or carried by nothing outside this host — and `remote` is the origin's URL for
  `pushed` and `already-on-origin` and JSON `null` for `no-remote`, present as `null`
  rather than omitted. This is deliberately the opposite of the house rule for a
  reported *document*, where a field holding nothing is left out: this payload is one
  kind with one shape, and a reader classifies it by `outcome` **alone** and never by
  which fields are present — so a `no-remote` record says both "there is nowhere this
  went" and "this is the commit at risk", and a payload a reader merely failed to
  understand can never be mistaken for a branch that is nowhere.

  At `development`: this is the work being made,
  kept — a `local-direct` identity has no Review phase and would never see it there.
  It is written to the branch's own session stream where the branch belongs to a
  recorded session, and otherwise to a synthetic stream token, `preserve-<slug>`, which
  is what `publish-branch-<slug>` and `recover-<slug>` already are.

  **It is deliberately not `push`.** The one producer of that kind is the publication,
  and a reader counting pushes to find publications must not meet a preservation.

**Two reads show it, and neither says the branch is published.** `onevcs status
<branch|session|commit>` reports the branch as on its origin at that commit while
still unpublished, read back from the recorded stream: the `--json` report's `version`
moves to `8` with `branch.on_origin`, and the reason is in the version's own doc
comment beside the seven already there. `onevcs recoverable` says so per row — a word
in the human table, and an additive optional field on `Recoverable`,
`on_origin: Option<OnOrigin>`, carrying the remote and the commit, absent when the
branch was never preserved. The row still carries the `recover_command` it carried
before: being on the origin changes nothing about what lands it, which is the whole
point of the verb being called *preserve*.

```rust
pub struct OnOrigin { pub remote: String, pub commit: String }
```

**And the report goes on listing the branch, which takes one narrow change.** A
preserving push updates the pushing repository's own `origin/<branch>`, and that is
what `recoverable`'s branch listing measures a branch against — so without this a
branch would vanish from that report the moment it was preserved, which is the opposite
of what preserving it promised. So the listing is the union of what it always was with
the branches this host's own `branch-preserved` records name. Nothing else about which
branches the report covers moves, and the other readers of that question — the session
close, the run-root reclaim, and the sweep's retention rule — are untouched, because
they ask whether letting a clone go would lose work, and a branch the origin carries
loses none.

### A push the merge path refused with nothing captured is diagnosed by how it ended

A publishing push is verified by the repository's own merge path, and what that path
wrote is the whole of the account a refusal can give. A push that wrote **nothing** —
which is what a `git push` a signal terminated leaves behind — therefore used to be
reported as `rejected by the merge path: .`, indistinguishable from a tree the merge
path turned down and diagnosable only by running the whole gate again.

Such a refusal now says that the merge path wrote nothing, and says how the push
itself ended: `exited with status N`, or `was terminated by signal N (NAME)` for the
signals a bounded command here meets, and `was terminated by signal N` for any other.
Where a read of the push's own pipes stopped short, that failure is reported beside
it, so an answer this process could not read whole is never reported as one the
command never wrote.

A refusal that **did** capture output is reported exactly as before: git's own per-ref
summary, the pointers at the preserved evidence, and an excerpt of what it wrote. The
failure kind is unchanged in both cases — `push-rejected`, exit code `1` — and no
`FailureKind` is added.

Event kinds added: none.

### A change request a `checks-unsettled` close stopped watching is reconciled once

A `change-auto` publication watches the host for a fixed span and closes
`checks-unsettled` when that span runs out. The merge often happens after it, and nothing
afterwards asked: the landing tiers read stored records and the base's history, a status
read deliberately never fetches, and the host is asked only which change requests are
*open* — where a merged one is simply absent. A change merged five seconds after its last
required check completed therefore went on being reported `closed without landing`, and
the next attempt republished work the base already carried.

**A `status`, a `release status` or a `publish` that meets a recorded change request after
such a close asks the host once.** The question is asked in exactly one state — this host
recorded a change request for the branch, it asked the host to land it, and no landing is
recorded for it — and at most once per read, so a read that establishes the landing is the
last one to ask. Where the host reports it merged, that merge commit is recorded as the
landing the way a witnessed landing is recorded: the publication checkout is
fast-forwarded onto it, each automated release target's baseline is captured at it, and
the merge is written to the stream that opened the change. The read that found it then
answers from that record — its landing tier, its publication state, and its planner
guidance all recomputed in the same pass.

A change request the host reports open or closed-unmerged, and one the host cannot be
asked about at all, each leave the record exactly as it stands.

`landing_status` asks nobody. The contract fixes its signature with no `Providers`, so it
is the one landing read that consults no host and decides from history alone.

Event kinds added: none — a landing found this way is recorded as the existing
`change-merged`.

### One torn run clone is a finding, never the failure of its identity

An identity keeps a clone per run, and the reads that answer for a piece of work search
every one of them: a commit is looked for across every copy of every identity, and a
branch is judged in each copy holding it. A git failure in any one clone used to end the
whole read, so six zero-byte loose objects in one dead clone made the release answers for
two unrelated landed changes refusals until a person found and repaired it by hand.

**An identity-wide `status`, `release status` or session-close read isolates a clone git
will not read, and goes on across the rest.** The clone answers for nothing in that read,
and is reported as a per-session finding naming the clone, the session whose run clone it
is where a record says so, and what git said about it. `status` carries it among the
report's `notes`; `release status` writes it to stderr as a warning beside an answer that
is otherwise exactly what an intact identity gives. Where the copies that did read cannot
decide the landing — `no` or `unknown` — `release status` answers *not answered*, naming
the torn clone, rather than `not-landed`: that answer is the absence of evidence, and the
torn clone is where the evidence would have been. An answer a record decided is unaffected.

**A landed session whose disposable clone git will not read closes from its landing
record.** The clone is asked directly — every ref's objects listed — only once the ordinary
close has failed, so a refusal this crate makes on purpose goes on refusing. Where it is
unreadable and the session's work is recorded as landed, the close succeeds, leaves the
clone exactly as it is for whoever repairs or removes it, and says so on stderr. A session
with no landing record still refuses, with git's own words, because its clone may hold work
nothing else carries.

Event kinds added: none.

One existing kind gains fields: `session-closed` gains, on a close taken from the landing
record, `landed` (the landing commit), `unreadable_clone` (what git said) and the existing
`retained` naming the clone left in place.

### Session teardown waits for repository readers

Session teardown excludes onevcs's bounded read-only repository reads across an
identity's managed checkouts. Read-only reads share their turns with each other;
a close waits for every admitted read before asking which processes occupy its
run root. One turn covers the read's session records and git commands, including
a change-request read's refresh of remote refs, so teardown cannot enter between
its steps. Each admitted checkout retains a shared per-checkout lease even when
the read yields its identity turn to fetch objects. Close waits for that lease
before taking its identity turn. Other removers already holding an identity turn
keep a checkout whose reader has yielded, so that reader can resume. A close
retains a per-checkout lease while yielding its identity turn for repository
hooks. From the moment a close holds that lease, every read treats the closing
session as absent: one addressed to it answers that it is being torn down,
naming it, and none starts a process in its clone or worktree. Reads admitted
during the hook yield, including a hook's own `status`, traverse every other
checkout. A refused or failed close releases that lease, and process death
releases it in the operating system, so a lease file a dead closer left behind
is stale and hides nothing; neither outcome hides a session from subsequent
reads. No environment variable or flag changes any of this. A
read arriving after teardown either reads the remaining checkouts or answers
that the session it names no longer exists, naming that session, without
starting a child in a removed directory. A record removed after a listing
enumerated it contributes nothing to that listing; unreadable or invalid records
still refuse the read. Managed-clone reclamation, retirement and pool removal
use the same exclusion. Other processes working inside the run root still refuse
closure with the existing occupancy diagnostic.

Only a teardown of a session's checkout refuses a read of that session. A
teardown is a holder of the per-checkout lease that tears the checkout down: a
close, a reclamation or retirement removing a run root, and a pool removing or
rebuilding a slot. Each also holds that checkout's removal marker
(`onevcs-removing-<family>-<name>.lock`, beside the lease), and a read that meets
one answers that the session is being torn down, as above. Every other holder
only probes or tidies a checkout it does not remove — retirement deleting a
branch's copies, a slot's return, a reclamation before it has found a run root
abandoned, a pool examining a broken slot — and holds the lease without the
marker. A read of a session (the library's `session` read, and every repository
read in its checkout) that meets such a probe waits for it to end, bounded by
`ONEVCS_LOCK_TIMEOUT_SECONDS`, with its identity turns yielded as a write yields
them, and then reads the session as the probe left it; a census that passes over
busy checkouts still passes over a probed one without waiting. The lease, not the
marker, is what excludes readers, so a read admitted after a probe holds the
lease and the checkout's removal waits for it, and a read that was waiting when a
teardown took the lease answers that the session is being torn down or, where
the teardown completed between two askings, reads the record it left. A process
running onevcs 0.56.7 or earlier marks no teardown, so a read waits out its
teardowns as probes and then reads what they left.

That exclusion is between processes. Within one process — an embedder calling the
library from several threads — threads holding or taking shared turns on one
identity never block one another, and no turn one thread holds blocks another
thread of the same process, so a thread holding a turn while it waits on a sibling
that takes one on the same identity cannot deadlock the process. The process holds
the identity's turn on behalf of all its threads, in the strongest mode any of them
holds: while one of its threads tears down, other processes' readers and teardowns
wait for it; once none does, other processes' readers proceed beside its remaining
readers again (on Unix, where the hold converts in place; elsewhere once its last
thread leaves). Turning a shared hold exclusive cannot be done in place, so while
an upgrade waits for other processes' readers the process holds the identity's
upgrade intent lock instead, taken before the shared hold is given up; a teardown
in another process that is granted the read lease while that intent is held hands
the lease back and waits for the upgrade, so it never enters while the upgrading
process's readers are inside. The intent covers only readers that the shared hold
covered when the intent was taken: if the upgrading process's last reader leaves
before then, its shared hold goes with that reader, and a reader of that process
arriving afterwards waits for the upgrade to settle rather than entering under
neither lock. A process running onevcs 0.56.6 does not honour the
intent lock, and its teardown can enter during another process's upgrade wait. A teardown in one thread therefore does not wait for a sibling
thread's read; what keeps it out of a checkout that read has admitted is the
per-checkout lease, which close waits for and every other remover passes over,
exactly as between processes.

### A session record carries the labels its opener stamped, and the listings filter on them

**The join between a run and the session its node opened belongs on the session
record.** The engine that opens a session stamps what it knows onto that dispatch's
*events* — run, node, launching session — and no listing here reads an event stream, so
a consumer asking "which of these preserved branches are mine" had to join records it
does not own. Now `session open` takes `--label KEY=VALUE`, repeatable, and stores the
pairs on the session record as a string-to-string map. A key is `[A-Za-z0-9_-]+`; a
value is any string without a newline; a key given twice is refused, as is a pair that
is not one, with a non-zero status and before any session is cut. What a key *means* is
the caller's to declare — `run`, `node` and `launcher` are what one engine stamps, and
this crate stores and filters any key. A pin that resumes an open session takes each
key the request names over the one the record had and keeps the rest.

**The stored shape** is one optional key on the version 3 record, `"labels":
{"<key>": "<value>", …}`, omitted when there are none — so a record written before this
amendment, and one written without labels, is byte for byte what it was, and either
reads as an empty map.

**`session holders` reports and filters by them.** Every holder carries `labels` — an
empty object for a session opened without any — and `--label KEY=VALUE`, repeatable,
answers only the holders whose labels carry every pair given. A pair nothing carries is
an empty answer with status `0`, not a refusal: "nobody of that run is here" is an
answer to act on.

```rust
// Two declared types each gain one field, and nothing else about them moves:
//   SessionRequest  pub labels: BTreeMap<String, String>   // stored on the record; empty asks nothing
//   SessionHolder   pub labels: BTreeMap<String, String>   // always written, `{}` for none
```

```
onevcs session open REPO [--branch B] [--branch-name N] [--branch-prefix P] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--label KEY=VALUE]... [--refuse-conflicts] [--caller-merges-base] [--worktree-of TOKEN] [--sealed-root DIR] [--from-bundle PATH]
onevcs session holders REPO [--label KEY=VALUE]... [--json]
```

**Every `recoverable` row says which session it belongs to, and the report filters on
that.** The listing a `Stop` hook reads is `onevcs recoverable --json`, and it could
not answer "which of these are mine" at all: a row named a branch and a checkout and
nothing that joined it to a run. Every row now carries two more keys, beside every
field it carried before and with the same values:

- `session` — the token of the newest session record naming the row's branch, or
  `null` where no record on this host names it, which is what a `worktree-agent-*`
  orphan reads as. Newest is the end of that branch's chain of retries, an open
  record preferred, which is the record `onevcs status` already answers for the
  branch with.
- `labels` — that session's labels, and `{}` where it has none or `session` is
  `null`.

Both are always written, `null` and `{}` included, so a reader routing on them meets
the key on every row.

**`--label KEY=VALUE` and `--session TOKEN`, both repeatable, narrow the report**, and
each combines with the other and with `--repo`. One meaning covers both: a row is
answered with when some session record of this host naming its branch was selected —
by token, by carrying every label pair asked for, or by both. So a branch a retried
session continued is still that session's, which is what *the branches a session holds
or held* means. A session token no record on this host names is refused **by name**
with a non-zero status, because "nothing of that session is left to publish" and
"there is no such session" are different answers to act on; a label pair nothing
carries is the first of those and answers an empty report with status `0`. A filtered
row has exactly the shape an unfiltered one has.

The filters narrow what is *read*, not only what is printed: an identity no selected
session belongs to, a checkout none of them can hold a branch in, and a branch name
none of them holds are never opened, listed or decided. That is the property the
consuming host's hook needs — it asks this at the end of every turn under a ten-second
bound — and it is why the flags are here rather than in a consumer's own filter over
the whole report.

```rust
pub trait Vcs {                              // the declared methods, unchanged, plus:
    fn recoverable_matching(&self, scope: Scope, selection: &Selection)
        -> Result<Vec<Recoverable>>;         // defaulted: filters what `recoverable` answered
    fn preserved_matching(&self, scope: Scope, selection: &Selection)
        -> Result<Vec<Recoverable>>;         // defaulted the same way
}
pub struct Selection { pub sessions: Vec<SessionToken>,
                       pub labels: BTreeMap<String, String>,
                       pub detail: Detail }   // empty asks for everything at Full

// One declared type gains two fields, and nothing else about it moves:
//   Recoverable  pub session: Option<SessionToken>             // always written, `null` for none
//   Recoverable  pub labels: BTreeMap<String, String>          // always written, `{}` for none
```

```
onevcs recoverable [--repo PATH] [--all] [--label KEY=VALUE]... [--session TOKEN]... [--detail <full|decision>] [--json]
```

Event kinds added: none.

### A reference that resolves to nothing is its own kind, so a fallback can route on it

`release_status` answers a reference naming no work this host knows with
`Error::UnresolvableReference` rather than `Error::Invalid`, and so does every other read
that resolves one through the same four-spelling search: `onevcs status`,
`landing_status` and `acknowledge_release`. It carries the reference as it was asked
about, and the reason `Error::Invalid` carried word for word.

**A consumer that falls back from one spelling of a reference to another has to fire on
exactly this case, and never on an I/O failure or a host that refused.** The one that
made this necessary is onepipeline's release asker, falling back from a squash commit to
the change request it settled. Telling those apart by matching the reason's prose is what
there was, and it breaks silently the day the wording changes.

**Nothing an operator sees moves.** The variant renders under `Error::Invalid`'s own
`invalid input:` prefix and carries the identical reason, and `FailureKind` — the
vocabulary fixed across the three libraries that route a publication's outcome — gains no
kind for it and reports one as `Invalid`. So every command's output and exit status for
this case is what it was, exit code `2` included; the typed answer is for the router, and
a reworded refusal would be the breaking change this exists to prevent.

**It is answered at four refusals and nowhere else**, which are the four ways a reference
can name no work here: nothing answers to it at all — no change request `onevcs` opened,
no session token it printed, no branch a checkout or run clone of a registered identity
holds, and no commit one of those branches carries — in both of that refusal's spellings,
the whole-host one and the one narrowed to a named repository; a change-request URL no
`onevcs` on this host opened and whose repository's host does not attest that it landed
(see the next section); and a change-request URL whose branch no checkout or run
clone holds, again in both spellings.

**A record this host holds and cannot read is not a reference this host cannot resolve**,
and the two are separated on purpose: a change-request URL whose recorded stream names no
branch, or names a branch git would not accept, keeps `Error::Invalid`. So does a
reference resolving to work in *another* repository than the one asked about — it named
work this host knows. A consumer that retried a malformed record as though it were an
unknown reference would be routing on a misclassification, which is the failure this
variant exists to end rather than to move.

```rust
// `Error` gains one variant; it is `#[non_exhaustive]`, which is what makes that additive:
Error::UnresolvableReference { reference: String, reason: String }
    // reference: as it was asked about, so a router names it without parsing the reason
    // reason: exactly what `Invalid` carried; the CLI prints it under the same
    // `invalid input:` prefix and exits 2
```

Event kinds added: none.

### A change request another host opened resolves through the registered repository's host

A change-request URL no stream on this host records used to be refused outright, so work
a session on *another* host opened and landed — or work landed before this host kept
records — could never serve as a landing here, and a release hold waiting on it answered
`not-answered` until somebody edited the graph by hand.

**Where no local record answers, the registered repository's host is asked.** `onevcs
status`, `onevcs release status` and `onevcs release acknowledge`, given a change-request
URL in a registered repository that no stream here records opening, read that change
request's standing from the host — the `RemoteHost::change_standings` read, against the
repository's registered base — and accept it only as a landing the host attests: merged
**into the registered base**, at a commit that base carries in the publication checkout
(fast-forwarded once where it has not yet seen the merge). That resolves the reference
to the change request's head branch in that repository, with the merge commit as its
landing. The landing is recorded the way a standings read records a merge into the root —
a `change-merged` on the change request's own stream, the release baselines captured
under the existing rules — so `landed.evidence` is `recorded-landing` naming that commit,
and `change-request` naming it and the URL only where the record could not be written.
A record or a copy here that already decided a landing for the branch still answers
first; the host never overrides a landing found locally, only the absence of one.

**Anything else is still refused, as the reference naming no work here it always was**:
`Error::UnresolvableReference`, the same `invalid input:` line and exit `2`, the reason
beginning with the words it always did and then saying what the host reported — still
open and unmerged, closed without merging, merged into another branch, or merged at a
commit the base does not carry — or that the host could not say. A URL in a repository
this host has not registered, or on a host no implementation here asks, is refused as
before. A merged head branch git would not accept as a name is a malformed answer rather
than an unknown reference, and keeps `Error::Invalid`. No flag is added.

**Which entry points ask.** The command line asks the host it was handed;
`release_status` and `acknowledge_release` ask the real host, as `release_status`
already did for a late merge. `release acknowledge` asks the host this one question and
not the late-merge one, so it still writes no record of a merge this host opened and
stopped watching. `landing_status` takes no `Providers` and asks no host, so it refuses an
unrecorded URL as before. A resumed publication's `publication-resumed` and every other
local record are read exactly as they were; the host is asked only when none answers.

Event kinds added: none.

### Session state this host cannot read is refused, never read as state it does not have

The listing every session read is decided from used to answer an **empty list** where
the session directory would not list, and to skip a record that would not load. That
made unreadable state and absent state the same answer, and what reads it decides
about absence: whether a slot is free, whether a run root is anybody's, whether a
record is litter. A sweep, a pool prune, the placement shed, a maintenance claim and
the reclamation in front of `session open` could each therefore remove or reuse a
workspace holding live work, and nothing anywhere said the state had been unreadable.

**A session directory that is there and will not list, and a record that is there and
will not load, are each refused, naming what could not be read** — the directory, or
the record by its path. **A session directory that is not there is still an empty
list**, because a host that has never opened a session holds no records, which is a
fact rather than a failure.

The library operations a consumer sequences its own work behind answer that way:
`session_holders`, `recoverable`, `pool_maintain`, `workspace_capacity`, `preserve`
and `session` each return `Err` rather than answering from, or acting on, part of a
listing. Every destructive path refuses before it removes anything: `onevcs sweep`
decides about the session records before it reclaims a single workspace, `pool prune`
and the shed refuse before a slot is removed, and the reclamation of abandoned run
roots refuses rather than reading no records as no open sessions.

No signature moves, no type changes, and no new variant: what a caller meets is
`Error::Invalid` — exit code `2` — where an empty answer used to be.

Event kinds added: none.

### The command line is a rendering of typed operations, and every command has one

`onevcs::run` answers a process: an exit code and a line of prose. Twelve commands had
nothing else — the operation behind them was a private function over private values —
so a consumer embedding this crate had to spawn the binary and parse what it printed
to learn something the library already knew. `onepipeline` does exactly that for the
registered identities today, and one reworded display line breaks it silently.

The first of them is the enumeration `onevcs repos` prints:

```rust
/// Every repository identity this host has registered, in the order `onevcs repos`
/// lists them: one normalized origin — `host/owner/name` hosted, the origin path
/// local — per identity, which is the key every repository-taking operation takes.
pub fn registered_identities() -> Result<Vec<String>>;
```

It is the migration-aware loader's answer, so a registry an older build wrote is
migrated as this reads it exactly as the command migrates it, and the order is the
registry document's own — which is the order the unindented lines of `onevcs repos`
come out in. A registry this build cannot read is an `Err` naming what could not be
read and never an empty list: "this host has registered nothing" and "this host's
registry could not be read" are opposite facts, and a caller acts on only one.

It takes no `Providers`, for the reason `session_holders` does not: the registry is
this host's own document, and there is nothing here for a supplied implementation of
either interface to answer.

**Every other command that had no library form gains one, and the parity is held by a
test.** The operations below are what the remaining handlers call, and each handler
does nothing afterwards but render what it was handed — so a command's output and its
exit code are one decision spelled twice rather than two paths that could disagree.
`every_command_renders_a_typed_library_operation` in `tests/contract.rs` reconciles
that three ways, so a command added without an operation — or with one buried inside
its handler — fails the gate rather than reopening the gap this amendment closes: the
table's commands are exactly the parser's leaves, each operation is named as a value
and so must exist with that path, and the handler `app.rs` dispatches each command to
is read out of the source and must be the one that calls it.

```rust
/// `onevcs register`: the identity a checkout's origin resolved to, the policy it
/// publishes under, and what covers its merge path.
pub fn register_checkout(path: &Path, origin: Option<&Url>) -> Result<Registration>;
pub struct Registration { pub identity: String, pub alias: String,
                          pub checkout: PathBuf, pub gate: String,
                          pub policy: ResolvedPolicy, pub coverage: MergePathCoverage }
pub struct ResolvedPolicy { pub publication: MergePolicy, pub publication_from: String,
                            pub approvals: Approvals, pub approvals_from: String }
pub enum MergePathCoverage { PrePushHook(PathBuf), RequiredChecks, None }

/// `onevcs repos`, with and without `--audit-gates`.
pub fn repositories(providers: &Providers<'_>, audit: GateAudit)
    -> Result<Vec<RegisteredRepository>>;
pub enum GateAudit { Skipped, Asked }
pub struct RegisteredRepository { pub identity: String, pub gate: String,
                                  pub checkouts: Vec<RegisteredCheckout>,
                                  pub required_checks: Option<RequiredChecksAnswer> }
pub struct RegisteredCheckout { pub alias: String, pub path: PathBuf,
                                pub audit: Option<CheckoutAudit> }
pub struct CheckoutAudit { pub policy: ResolvedPolicy, pub coverage: MergePathCoverage }
pub enum RequiredChecksAnswer { NotHosted, Unreadable { reason: String },
                                Answered { base: String, checks: RequiredChecks } }

/// `onevcs resolve`.
pub fn resolve_repository(providers: &Providers<'_>, repo: &str) -> Result<ResolvedRepository>;
pub struct ResolvedRepository { pub identity: String, pub alias: String, pub origin: String,
                                pub gate: String, pub publication_checkout: PathBuf,
                                pub policy: ResolvedPolicy }

/// `onevcs publish-branch` and `onevcs recover`: one path, and provenance is the
/// whole of what separates them.
pub fn publish_branch(providers: &Providers<'_>, request: &BranchPublishRequest)
    -> Result<PublishOutcome>;
pub fn recover(providers: &Providers<'_>, request: &RecoverRequest) -> Result<PublishOutcome>;
pub struct BranchPublishRequest { pub repo: PathBuf, pub branch: String,
                                  pub title: Option<Subject>, pub body: Option<String>,
                                  pub policy: Option<MergePolicy> }
pub struct RecoverRequest { pub repo: PathBuf, pub branch: String,
                            pub title: Option<Subject>, pub body: Option<String> }

/// `onevcs status`. Its two renderings are its surface.
pub fn work_status(providers: &Providers<'_>, reference: &str) -> Result<StatusReport>;
pub struct StatusReport(/* the report's sections stay private */);
impl StatusReport { pub fn render(&self) -> String; }   // and `Serialize`: the --json bytes

/// `onevcs import`, `onevcs integrate`, `onevcs sync`, `onevcs sweep`.
pub fn import_branch(request: &ImportRequest) -> Result<Imported>;
pub struct ImportRequest { pub repo: PathBuf, pub branch: String,
                           pub from: Option<String>, pub under: Option<String> }
pub fn integrate(request: &IntegrateRequest) -> Result<Integration>;
pub struct IntegrateRequest { pub branches: Vec<String>, pub push: BasePush }
pub enum BasePush { Push, Keep }
pub fn sync(branch: Option<&str>) -> Result<Synced>;
pub struct Synced { pub identity: String, pub branch: String, pub checkout: PathBuf,
                    pub before: String, pub after: String }
impl Synced { pub fn moved(&self) -> bool; }
pub fn sweep(sweeping: Sweeping, min_age: Duration) -> Result<SweepReport>;
pub enum Sweeping { Rehearse, Reclaim }

/// `onevcs events`: one session's stream as the file its writers left, which is what
/// the command prints. `EventStream` beside it is the same file read as values.
impl EventLines {
    pub fn open(session: &SessionToken, filter: Option<EventFilter>) -> Result<Self>;
    pub fn read(&mut self) -> Result<Vec<EventLine>>;
    pub fn session(&self) -> &SessionToken;
}
pub struct EventLine { pub text: String, pub envelope: Option<Envelope> }

/// `onevcs artifact cat` and `onevcs rules check`.
pub fn read_artifact(id: &ArtifactId) -> Result<String>;
pub fn rules_check(repo: &str) -> Result<RulesCheck>;
pub struct RulesCheck { pub identity: String, pub checkout: PathBuf, pub rules: String,
                        pub matched: Option<MatchedRule>,
                        pub declaration: PolicyDeclaration,  // the repository-declared policy amendment's
                        pub policy: Option<ResolvedPolicy>,
                        pub trailer_prefix: String,
                        pub trailer_prefix_source: TrailerPrefixSource,
                        pub release: Option<ReleaseFacts> }   // the adoption amendment's
pub struct MatchedRule { pub index: usize, pub criteria: RuleMatch }
pub enum TrailerPrefixSource { RulesFile, BuiltIn }

// Re-exported beside them, because these operations answer in them: `Imported`,
// `ImportSource` and `Wrote`; `Integration`, `BranchOutcome`, `IntegrationStatus`
// and `IntegrationEnding`; `SweepReport`.
```

Four things about that surface are decisions rather than consequences.

**A mode a command spells as a flag is an enum here, never a bare `bool`.**
`GateAudit`, `BasePush`, `Sweeping` and `TrailerPrefixSource` each name two answers
that are different documents or different actions, and a call site spelling one of
them `true` says nothing about which way round it is. The flag stays a flag on the
command line, where it has a name.

**An operation takes `Providers` exactly where its command reaches an interface**, and
no other operation gains one: `repositories` does because the gate audit asks the host
what it requires, `resolve_repository` because the identity is resolved through the
seam, the two branch-keyed publications and `work_status` because they reach a host.
`register_checkout`, `import_branch`, `integrate`, `sync`, `sweep`, `rules_check`,
`read_artifact` and `registered_identities` take none, for the reason `session_holders`
does not: they read this host's own state root and its own documents, and there is
nothing there for a supplied implementation to answer.

**`integrate` and `sync` answer for the repository the current directory is in**,
which is what their commands have always done — the train reads its candidates out of
one publication checkout, and a sync only ever fast-forwards the branch a checkout is
already on. Widening either to take a repository argument is a command-surface change
and a separate question.

**`status`'s report stays a document rather than a dozen types.** It is versioned by
its own report version and held to checked-in goldens byte for byte, so what a
consumer reads is the JSON it already reads, plus the rendering a person reads. Making
its sections public would freeze a shape that is meant to keep moving under that
version — and `landing_status` beside it is still the *decision* on its own, asked of
every repository with no host consulted.

**Reading a stream as lines is not a second reader of it.** `EventStream` hands back
values and refuses a line that is not one, because a consumer acting on what a session
did must be told about a gap. `EventLines` hands back the file: the line its producer
wrote, and the envelope beside it where this build could read one. That is what
`onevcs events` prints, and it is why a stream a later build wrote still reads — a
command that refused what it could not parse would stop showing the one line somebody
most needs to see. Given a filter it is the stricter of the two, because an event has
to be read to be judged: a line that is not this session's envelope is refused there,
and a kind this build has no word for is left out.

**A kind a later build added reads only in a release that passes over unknown kinds,
and that starts at 0.15.0.** Every release from 0.15.0 on passes over a kind it has no
word for in `EventStream`, the reader of values. `EventLines`, the reader of lines, has
been public only since 0.31.0 and has kept such a line without an envelope since then.
`compat/tests/unknown_kind.rs` holds the pinned 0.32.2 to it: its
`EventLines` keeps the line and offers no envelope for it, and its filtered read and
its `EventStream` leave it out. 0.13.0 and 0.14.x cannot read it. Their `kind` is a
closed `#[serde(rename_all = "kebab-case")] enum EventKind` with no
`#[serde(other)]`, so a line of a later kind fails as an unknown variant.
`compat/tests/released.rs` holds 0.13.0 to an added *field*, `phase`, and to nothing
about an added kind. A consumer on a release before 0.15.0 has to upgrade before a
producer writes a new kind.

Event kinds added: none.

### A branch this crate cuts takes the host's prefix, and a caller may name the rest

**The user ruled that this surface be added, and the manager of the run
`human-readable-branches` relayed that ruling and authorized this record.** In the
user's own words: *"I have noticed we have branch names from onevcs that are just
based on the session ID and are not human readable and I want to get the branches to
human readable"*, and *"so for me a branch in total would be something like
nick/ENG-123/aio-adopt-op"*. `onevcs/s-8e46468e4147` tells a person reading `git
branch`, a change request's header, or the host's branch list nothing at all. Two
things follow, and both reach only a branch this crate **cuts** — no verb that reads,
publishes, preserves, imports or lands an existing branch prefixes, suffixes or
sanitizes anything, and a publication comparing a branch against its base is
untouched.

**The prefix is one host setting, resolved in three layers.** One string put in front
of every branch this crate cuts — `nick/` — host-wide, with no per-identity rule: it
is a namespace belonging to the person using the host rather than to any repository,
so a fourth matcher vocabulary over identities would be a matcher for a value that
does not vary by identity. The layers are the order `workspaces.yml`'s own settings
resolve in: **a request's own override** — `--branch-prefix P` on the verb that cuts a
branch, `SessionRequest::branch_prefix` on the seam — beats **`ONEVCS_BRANCH_PREFIX`
in the environment**, which beats **the host file**, which beats the shipped default
of *no prefix*. The resolved value names the layer that decided it, the way the pool's
`Sourced { value, from }` already does. **Unset at every layer adds nothing**: the
branch is byte for byte the name it was before this amendment. An empty value at any
layer is that layer saying it wants none, and the environment's is trimmed, because no
ref name can carry whitespace and a variable a shell script exported arrives with
whatever that script left on it. A prefix no branch name can be built on — one git
would refuse at the head of a ref — is refused where it arrives, naming the layer that
set it and the name it would have cut.

**The file is `$ONEVCS_HOME/branches.yml`**, a `version: 1` document beside
`rules.yml`, `releases.yml` and `workspaces.yml`, carrying this one key. A separate
file for the reason those three are separate, which is this crate's own convention for
a host setting: an older `onevcs` sharing the host reads byte-identical siblings and
simply goes on cutting unprefixed branches. It is read the way the other host files
are — a version *below* this build's is refused by number, a later one is read as this
shape with what it names beyond it ignored, and no `deny_unknown_fields`, because an
older build refusing an operator's whole file would stop every session on the host.
Absent, the prefix is empty and a host that never writes it is unchanged.

```yaml
version: 1
prefix: nick/
```

**`SessionRequest` gains a name to cut, distinct from `branch`.** `branch` already
means *continue this branch if anything carries it, else cut it at exactly this name*,
so a rendered name cannot arrive there: a collision would silently continue somebody
else's branch instead of taking a suffix. `branch_name` is a *proposal*, and this
crate does all four things a proposal needs, in this order — **sanitize, prefix,
first-free numeric suffix**:

- *sanitize*: the proposal is made a name git accepts. Every character outside
  `A-Za-z0-9`, `-`, `_`, `.` and `/` becomes `-`, runs of `-` and of `.` collapse, each
  slash-separated component is trimmed of the leading and trailing `-` and `.` git
  refuses there and of a `.lock` suffix, and a component left empty is dropped.
- *prefix*: the resolved prefix is put in front of the **sanitized** name, and the
  whole result is validated again as one ref — so a prefix and a name each usable alone
  cannot compose into one that is not.
- *suffix*: the first free of `<name>`, `<name>-2`, `<name>-3`, … , searched against
  both the identity's local branches — every registered checkout and run clone of it —
  and its origin's, because a name taken on either is a name this session cannot have.

Three things are refused rather than silently replaced by the derived default, each
naming the proposal: one that sanitizes to nothing, one whose sanitized and prefixed
form git still would not accept, and one no suffix within the search can make free. A
request naming **both** `branch` and `branch_name` is refused naming both: they are two
answers to one question.

**`branch` is untouched.** It is matched, resumed and cut exactly as before, is never
prefixed, never suffixed and never sanitized beyond the validation it always had, and
still takes the `resumable` and `continuation` paths — so every pinned resume, every
retry naming a branch, every publication-retry re-dispatch and every stacked dependent
keeps the branch it had. The derived `onevcs/<token>` default is prefixed and takes no
suffix search: it is that token's own and can stand for nothing that already exists.

The testing crate's implementations accept `branch_name` and cut at it, and
deliberately do not approximate the rest: the prefix is read out of a state root no
provider has and the suffix is searched over checkouts and an origin no provider has,
so a name a provider is given is taken as proposed and refused where git would refuse
it. A consumer proving the prefix, the sanitizer or the collision suffix drives the
real `onevcs`.

```rust
// One declared type gains two fields, and nothing else about it moves:
//   SessionRequest  pub branch_name: Option<String>     // a name to cut; sanitized, prefixed, suffixed
//   SessionRequest  pub branch_prefix: Option<String>   // this open's own prefix, over every layer

pub mod branches {                                       // the host setting, beside `workspaces`
    pub const VERSION: u32 = 1;                          // the branches file this build writes
    pub const PREFIX_ENV: &str = "ONEVCS_BRANCH_PREFIX"; // the environment layer
    pub struct BranchesFile { pub version: u32, pub prefix: String }   // empty adds nothing
    pub fn default_path() -> Result<PathBuf>;            // $ONEVCS_HOME/branches.yml
}
```

```
onevcs session open REPO [--branch B] [--branch-name N] [--branch-prefix P] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--label KEY=VALUE]... [--refuse-conflicts] [--caller-merges-base] [--worktree-of TOKEN] [--sealed-root DIR] [--from-bundle PATH]
```

Event kinds added: none.

One existing kind gains a field: `session-opened` gains `branch_prefix` — `{"prefix":
…, "from": …}`, the prefix and the layer that decided it — written **only** where one
was put in front of the branch that session cut, so a host that configures none, and a
session that continued a pinned branch, write the payload they always wrote.

### A finished branch is retired once it provably holds no work beyond its base

Branches whose work already landed, or was replaced by a retry that landed, used to pile
up on the host as "unpublished". Nothing retired them, so every stop check went on naming
them, and the only ways out were to land such a branch again — duplicating merged work —
or to acknowledge it, which left the branch, its origin copy and its row in place for
ever. **Anything that provably holds no work beyond its base now disappears on its own,
at the lifecycle moment the facts become known; a superseded attempt that still differs
from the base is surfaced for a person to decide on; and a pool slot is never removed.**
This amendment is the one source of the names, fields and statuses below, which the
`onepipeline` and `ai-orchestrator` sides restate rather than decide again.

**Classification.** `classify_retirement` answers one of three classes for an
`(identity, branch)`. A branch whose tip equals, or is an ancestor of, the tip of the
identity's base on its origin is not a finished branch at all: it is `keep` with reason
`is-base`, and so is the base itself.

- **`retirable`** — the branch holds no work beyond its base. At least one proof holds,
  and a read that fails on the way means the proof did not hold:
  - **`merged-change-request`**: a change request opened from the branch is recorded, or
    reconciled with the host, as merged, and the branch's tip less any trailing commits
    that change no content equals or is an ancestor of a head `onevcs` recorded pushing
    to it. A commit that changes no content is one whose tree equals its parent's, such
    as the `chore: record the landing of <branch>` commit a publication writes.
    *(Superseded by "A branch is merged only on its own repository's change request"
    below: the head is the one the host reports merging, never one `onevcs` pushed.)*
  - **`recorded-landing`**: a landing is recorded for the branch — a recorded landing
    commit, or a `<prefix>Landed-Commit:` trailer on the base — naming the branch commit
    that landed (the *landed point*). The record alone never makes a branch retirable:
    the proof holds only where the landed point is an ancestor of, or equal to, the
    branch's **current** tip and every commit after it up to that tip changes no
    content. A commit after the landed point that changes content fails this proof,
    whatever else carries the same change. `Landed::InPart` never counts.
  - **`content-identical`**: every path the branch changed between its fork point with
    the base and its tip is byte-identical on the base's current origin tip, and a path
    it deleted is absent there. Content-free trailing commits change no path.

  Every proof is evaluated against the branch's current tip, read from each place that
  holds it. Where the copies disagree, each copy's tip must be covered, or the branch is
  `keep`. Immediately before anything is deleted the tips are read again; a tip that
  moved is classified again from where it now stands, and nothing is deleted unless that
  is still permitted. Every local deletion is a compare-and-delete against the tip that
  was classified and the origin's is a push under a lease on it, so a copy that gains a
  commit after the re-read is refused by git itself — and whatever was already deleted is
  put back before it is classified again.
- **`superseded-with-changes`** — a `branch-superseded` record names the branch, its
  `landing` is reachable from the base's origin tip, and `content-identical` does not
  hold. A superseded branch whose content is identical is `retirable`.
- **`keep`** — everything else, with one reason word: `held-by-live-session` (an open
  session record over the branch whose owner is running, whose run root something is
  working in, or whose occupancy lease is held — or a pool slot such a session has it
  checked out in), `excluded` (the caller excluded it), `open-change-request` (a change
  request opened from it is neither merged nor closed; the host is asked once where the
  records do not decide it, and a host that cannot be read is `unknown`),
  `closed-change-request` (a change request opened from it was closed without merging),
  `checked-out`
  (a registered checkout has it checked out), `dirty-worktree` (a worktree over it has
  uncommitted changes), `unmerged-unique-commits` (none of the above, and no proof
  holds), `unknown` (a read needed to decide failed), or `is-base`. Once any `keep`
  reason applies, nothing is deleted.

When unsure the answer is `keep`: a false retirement destroys work, and a false `keep`
costs one row.

**What retiring does, in this order, only after the class permits it.** (1) It deletes
`refs/heads/<branch>` from every place that holds it — every registered checkout of the
identity, the clone of every pool slot found by listing the pool directory itself rather
than only the slots a session record names, and every run clone — standing a clean
worktree that has it checked out off it first. (2) It deletes the origin's copy where
`git ls-remote` shows one, with `git push --delete --no-verify`, because a deletion lands
nothing and must not run a merge-path gate; a copy already absent is not an error.
(3) It closes every session record over the branch whose owner is not running, and
removes its run root under `runs/` where the clone there holds nothing else unpublished.
(4) It **never removes a pool slot**: a slot that held the branch is returned the way a
session close returns one — detached onto the integrated base, reset, cleaned of
untracked files while keeping ignored ones, and cleared of the configured delete paths —
keeping its directory, clone and `slot.json`, so it reads `Idle` in `pool status`.
(5) It writes a `branch-retired` event. Afterwards `recoverable`, with or without
`--all`, reports no row for the branch; `status <branch>` reports the retirement;
`landing_status` and `status` answer a branch retired `retirable` as landed, with the
retirement and its proof as the evidence; retiring an already-retired branch is a no-op
that exits `0`; and where one place cannot be deleted from, the event names what was
and was not done, the verb exits non-zero, and a re-run finishes the job.

```rust
pub struct BranchRef { pub identity: String, pub branch: String }
pub struct RetirementQuery { pub repo: Option<String>, pub branch: String }
pub enum RetireMode { Lossless, Reclaim, Discard }
pub struct RetireRequest { pub repo: Option<String>, pub branch: String, pub mode: RetireMode,
                           pub dry_run: bool }
pub struct RetirePass { pub scope: Scope, pub exclude: Vec<BranchRef>, pub dry_run: bool }
pub struct Supersession { pub repo: String, pub branch: String, pub superseded_by: String,
                          pub landing: String, pub labels: BTreeMap<String, String> }

pub fn classify_retirement(providers: &Providers<'_>, query: &RetirementQuery) -> Result<Retirement>;
pub fn retire(providers: &Providers<'_>, request: &RetireRequest) -> Result<Retired>;
pub fn retire_finished(providers: &Providers<'_>, pass: &RetirePass) -> Result<RetirementPassReport>;
pub fn record_supersession(supersession: &Supersession) -> Result<()>;

// The answers, field for field the JSON below:
pub struct Retirement { pub class: RetirementClass, pub reason: Option<KeepReason>,
                        pub identity: String, pub branch: String, pub tip: Sha,
                        pub base: String, pub proof: Option<RetirementProof>,
                        pub content_free_commits: Vec<Sha>,
                        pub superseded_by: Option<SupersededBy>,
                        pub differing_paths: Vec<String>, pub holders: Vec<BranchHolder> }
pub enum RetirementClass { Retirable, SupersededWithChanges, Keep }
pub enum KeepReason { HeldByLiveSession, Excluded, OpenChangeRequest, ClosedChangeRequest,
                      CheckedOut, DirtyWorktree, UnmergedUniqueCommits, Unknown, IsBase }
pub enum RetirementProof { MergedChangeRequest { change_url: Url, head: Sha },
                           RecordedLanding { commit: Sha },
                           ContentIdentical { base_commit: Sha } }
pub struct SupersededBy { pub branch: String, pub landing: String,
                          pub labels: BTreeMap<String, String> }
pub struct BranchHolder { pub kind: BranchHolderKind, pub location: String }
pub enum BranchHolderKind { Checkout, Slot, RunClone, Origin }
pub struct Retired { pub retirement: Retirement,   // flattened into the object below
                     pub outcome: RetireOutcome, pub deleted: Vec<BranchHolder>,
                     pub failed: Vec<FailedHolder>, pub slots_returned: Vec<PathBuf>,
                     pub run_roots_removed: Vec<PathBuf>,
                     pub sessions_closed: Vec<SessionToken> }
pub enum RetireOutcome { Retired, WouldRetire, AlreadyRetired, Kept, Incomplete }
pub struct FailedHolder { pub kind: BranchHolderKind, pub location: String, pub error: String }
pub struct RetirementPassReport { pub dry_run: bool, pub examined: Vec<Retired> }

// Each word a rendering and a reader share, spelled as the JSON spells it:
impl RetirementClass { pub fn as_str(self) -> &'static str; }
impl KeepReason { pub fn as_str(self) -> &'static str; }
impl BranchHolderKind { pub fn as_str(self) -> &'static str; }
impl RetireOutcome { pub fn as_str(self) -> &'static str; }
impl RetirementProof { pub fn kind(&self) -> &'static str; pub fn commit(&self) -> &str;
                       pub fn describe(&self) -> String; }
impl Retirement { pub fn evidence(&self) -> Vec<String>; pub fn verdict(&self) -> String; }

// Two declared types each gain one member, and nothing else about them moves:
//   Recoverable      pub retirement: Option<Retirement>   // every row onevcs answers carries it
//   LandingEvidence  Retired { commit: Sha, proof: RetirementProof }   // tier `retired`
```

They are free functions rather than methods on `Vcs`, for the reason `preserve` is one:
a method there would break every outside implementor of the trait. With `repo: None` the
branch is resolved across the registered identities, and refused, naming the
candidates, where more than one holds it. `RetireMode::Lossless` permits `retirable`
alone, `RetireMode::Reclaim` `superseded-with-changes` too, and `RetireMode::Discard`
also a `keep` whose one reason is `unmerged-unique-commits` (see below). `retire_finished` is the
automatic pass: it first reconciles, once, a late merge for any branch whose change
request was opened and whose landing is unrecorded — through the same
`reconcile_late_merge` a `status` read makes — then retires every `retirable` branch in
scope, never acts on `superseded-with-changes`, and lists each branch it examined with
its `Retirement` and its `outcome`. It examines the local branches of every place an
identity keeps work that this host's records name or that hold commits no origin ref
has; a branch only the origin holds is somebody else's, and a pass acting host-wide
leaves it alone. `record_supersession` takes `landing` as a full commit id or a change
request's URL, and is idempotent: the same identity, branch, superseding branch and
landing are recorded once.

```
onevcs retire BRANCH [--repo REPO] [--dry-run] [--json]
onevcs reclaim BRANCH [--repo REPO] [--discard] [--dry-run] [--json]
onevcs retire-finished [--repo REPO] [--exclude BRANCH]... [--dry-run] [--json]
onevcs supersede BRANCH --repo REPO --by BRANCH --landing SHA-OR-URL [--label KEY=VALUE]...
```

| Command | Acts on | Exit statuses |
|---|---|---|
| `onevcs retire` | `RetireMode::Lossless` | `0` retired, would retire, or already retired; `4` refused because the class is not permitted, printing class, reason and evidence; `1` retired in part, naming what was not deleted; any other non-zero is an error |
| `onevcs reclaim` | `RetireMode::Reclaim` | the same as `retire` |
| `onevcs reclaim --discard` | `RetireMode::Discard` | the same as `retire` |
| `onevcs retire-finished` | the pass | `0` unless the pass itself failed |
| `onevcs supersede` | records a supersession | `0` recorded or already recorded |

**The `Retirement` JSON** is the `--json` of `retire`, `reclaim` and — per examined
branch — `retire-finished`, each of which adds `outcome`, `deleted`, `failed`,
`slots_returned`, `run_roots_removed` and `sessions_closed` beside it; and it is the new
field `retirement` on every `recoverable --json` row. Every key is always written, `null`
and `[]` included. `reason` is set exactly for `keep`, `proof` exactly for `retirable`,
and `superseded_by` for `superseded-with-changes`; `differing_paths` is non-empty exactly
when the class is `superseded-with-changes` or `keep` with `unmerged-unique-commits`, and
a document whose fields contradict each other does not deserialize.

```json
{"class": "superseded-with-changes", "reason": null, "cause": null,
 "identity": "github.com/acme/project", "branch": "feature/first-try",
 "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c", "base": "main", "proof": null,
 "content_free_commits": ["2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e"],
 "superseded_by": {"branch": "feature/second-try",
                   "landing": "https://github.com/acme/project/pull/12",
                   "labels": {"node": "build"}},
 "differing_paths": ["src/lib.rs", "src/main.rs"],
 "holders": [{"kind": "checkout", "location": "/home/me/src/project"},
             {"kind": "slot", "location": "/home/me/.onevcs/workspaces/project/pool/1/clone"},
             {"kind": "run-clone", "location": "/home/me/.onevcs/workspaces/project/runs/s-abc/clone"},
             {"kind": "origin", "location": "https://github.com/acme/project.git"}]}
```

`proof` is `null` or one of `{"kind": "merged-change-request", "change_url": str,
"head": sha}`, `{"kind": "recorded-landing", "commit": sha}` and `{"kind":
"content-identical", "base_commit": sha}`.

**`recoverable` reports the classification and never acts on it.** By default it omits
a row whose class is `retirable`, as it already omits a landed branch, and `--all` lists
it with its `retirement`. A `superseded-with-changes` row prints, beside its `Resume:`
line, `Reclaim: onevcs reclaim <branch> --repo <publication checkout>`, followed by its
evidence: what superseded it and where that landed, the labels, and the differing
paths. It stays read-only: the classification it reports is made from this host's
records and local refs alone, asks no host, fetches nothing and deletes nothing, and a
read narrowed by `--session` or `--label` classifies from the places those sessions can
hold a branch in and no others. A `Recoverable` an implementation other than `onevcs`
answered omits the field.

**`status` reports the retirement.** A branch nothing on this host holds any more
resolves through its `branch-retired` record, and the report prints a `retired:` line
with the class, proof, trigger, mode and time; its JSON gains `retired` —
`{"class", "proof", "trigger", "mode", "at", "tip"}` — omitted, as every absent field of
this report is, for a branch nobody retired or a name re-cut since. `REPORT_VERSION`
is `9`, with its goldens. `status`, `recoverable`, `release status` and `session
holders` never delete anything.

**Where it runs by itself.** `session close` retires the branch of the session it
closed where its landing is recorded and it is `retirable` (`trigger: "session-close"`).
`onevcs sweep` gains the family `finished-branches`, which runs the pass (`trigger:
"sweep"`) — its JSON report gains `finished_branches`, the pass's report, and the text
report a `Finished branches:` section — and is covered by `--dry-run`; the age floor
does not apply to it and the live-holder refusals do. `retire_finished` itself is
`trigger: "pass"`, which is what an engine calls from its idle maintenance.

**No registry or session-record schema change.** `registry.json` stays at version 6 and
session records at version 3; the two records are stream event kinds under
`$ONEVCS_HOME/streams`, on one stream per identity and branch. An older `onevcs` from
0.15.0 on sharing the state root passes over them as kinds it has no word for, which
`compat/tests/retired.rs` and `compat/tests/unknown_kind.rs` hold the pinned 0.32.2
to. 0.13.0 and 0.14.x, whose `EventKind` is closed, refuse a line of either as an
unknown variant.

Event kinds added: `branch-superseded`, `branch-retired`.

- `branch-superseded` — `{identity, branch, superseded_by, landing, labels}`.
- `branch-retired` — every field always written:

```json
{"identity": "github.com/acme/project", "branch": "feature/done",
 "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c", "class": "retirable", "reason": null,
 "proof": {"kind": "recorded-landing", "commit": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c"},
 "superseded_by": null, "differing_paths": [], "mode": "automatic", "trigger": "sweep",
 "deleted": [{"kind": "checkout", "location": "/home/me/src/project"},
             {"kind": "origin", "location": "https://github.com/acme/project.git"}],
 "failed": [{"kind": "slot", "location": "/home/me/.onevcs/workspaces/project/pool/1/clone",
             "error": "cannot lock ref 'refs/heads/feature/done'"}],
 "slots_returned": ["/home/me/.onevcs/workspaces/project/pool/1"],
 "run_roots_removed": ["/home/me/.onevcs/workspaces/project/runs/s-abc"],
 "sessions_closed": ["s-abc"]}
```

  `mode` is `retire`, `reclaim`, `discard` or `automatic`, and `trigger` is `verb`,
  `session-close`, `sweep` or `pass`. Both kinds are at `integrate`.

One existing kind gains a field: a `push` of the branch's own name gains `head`, the
commit it put on the origin — what a change request opened from the branch carries, and
what `merged-change-request` asks the branch's content to be contained in. *(The last
clause is superseded by "A branch is merged only on its own repository's change request"
below: `merged-change-request` asks it of the head the host reports merging.)*

### A branch kept on purpose and never landed is discarded only by name

A branch somebody preserved deliberately — a measurement spike's harness and results,
kept for the work that follows it — holds commits nothing will ever land, and no retry
superseded it. It classifies `keep` with `unmerged-unique-commits`, which neither
`retire` nor `reclaim` deletes, and recording it as superseded by landed work would be a
false statement about its history. **So retirement gains a third mode, `Discard`, spelled
`discard` on the wire, which deletes such a branch when a person names it.**

```rust
pub enum RetireMode { Lossless, Reclaim, Discard }
```

```
onevcs reclaim BRANCH [--repo REPO] --discard [--dry-run] [--json]
```

A `RetireRequest` with `mode: RetireMode::Discard` permits everything `Reclaim`
permits, and also a `keep` classification whose **only** reason is
`unmerged-unique-commits`. It still refuses every other reason to keep a branch —
`held-by-live-session`, `excluded`, `open-change-request`, `closed-change-request`,
`checked-out`, `dirty-worktree`, `unknown` and `is-base` — so a discard never touches a
base, never closes a change request, and never deletes under somebody working. The classification
is unchanged; only what the mode permits moves. Without `--discard`, `reclaim` is
`RetireMode::Reclaim` exactly as above.

Its exit statuses are `retire`'s and `reclaim`'s: `0` retired, would retire, or already
retired; `4` refused because the class is not permitted, printing the class, the reason
and the evidence; `1` retired in part, naming what was not deleted. `--json` prints the
`Retired` document, whose classification is written exactly as it is today: a discarded
branch reads `"class": "keep"`, `"reason": "unmerged-unique-commits"`, `"proof": null`,
its `differing_paths`, and `"outcome": "retired"`. Every holder is deleted as `reclaim`
deletes it — registered checkouts, a slot (returned rather than removed), run clones,
and the origin — and the `branch-retired` event records `"mode": "discard"` beside that
classification, so a reader tells a discard from a reclaim by the mode. `status` reads
it back as `retired` with `class: "keep"` and `mode: "discard"`, and a discarded branch
is never answered as landed. `retire-finished`, `sweep`'s `finished-branches` family and
a session close never discard: `RetirePass` has no mode, and discarding is always a
request naming one branch. `REPORT_VERSION` is `11`, with its goldens, for a `retired`
that may now read `keep` under `discard`; no registry or session-record version changes,
and an older `onevcs` reading a `branch-retired` record whose `mode` it has no
word for reads no retirement there, as it reads any record it would not have written.

### A finished-branches pass reuses the verdict it recorded while nothing it read has changed

The pass above re-derived the same `keep` for the same branches on every run, and asked
the origin where each one was one ref at a time: on one host a `sweep --dry-run` over 639
branches took 1,336 seconds and 69,148 git and `gh` calls, 14,839 of them distinct, and
retired nothing. **So the pass — `retire_finished`, `onevcs retire-finished`, and `onevcs
sweep`'s `finished-branches` family alike — records each branch's verdict under
everything its derivation read, reuses it while every one of those inputs reads unchanged,
reads the origin's refs in one listing, and asks no existence or ancestry question twice.
A reused verdict never makes a branch retirable that a fresh derivation would keep.**
This amendment is the one statement of it; the `onepipeline` and `ai-orchestrator` sides
restate it from here.

**What is recorded.** Every branch a pass classifies gets a record of the verdict its
derivation reached — its `Retirement`: class, reason or proof, and evidence — and the key
it was derived under. A dry run records too: a record is a derivation, not an action.
`onevcs retire`, `onevcs reclaim` and `classify_retirement` neither read nor write one.

**What the key covers: everything the derivation reads.**

- The record's format version, and the version of the `onevcs` that wrote it; any other
  release derives again.
- The identity key and the branch.
- The base branch's name and the base's tip on the origin.
- Every copy: its place (kind and path, or the origin's URL) and its tip. The origin's
  copy is one of them where the origin has the branch, so its tip or its absence is in the
  key.
- The places the census could not read or list.
- A digest of every stream record the derivation reads for the branch — the recorded
  change request and landing, the heads pushed for it, the change request's own record,
  its supersessions and its prior retirement — and the landed-commit trailer prefix the
  rules name.
- Where the derivation asked the host about the branch's change request (`gh pr view`,
  `gh pr list`), what the host answered. A pass whose derivation would ask the host asks
  it again — or takes the answer the host gave within the last two hours, under "A host's
  answer about a change request that can still change is reused for two hours" below —
  and a different answer is a changed input.

A record is one JSON document: the format, the writer, the key, and the verdict beside
what reusing it has to ask again — where the derivation reached it (`early`, before the
checked-out and dirty-worktree checks, or `concluded`, from the proofs), whether the
derivation consulted the host about the change request, and the host's two answers. No
consumer reads one; the shape is spelled so the record and this text cannot drift apart.
*(Format `2`, from "A branch is merged only on its own repository's change request" below:
`history` is gone and `consulted` stands in its place, and a merged answer names the head
the host merged as well as the commit.)*

```json
{"format": 2, "onevcs": "0.35.0",
 "key": {"identity": "github.com/acme/project", "branch": "feature/unfinished",
         "base": "main", "base_tip": "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c",
         "copies": [{"kind": "checkout", "location": "/home/me/src/project",
                     "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c"}],
         "unreadable": [],
         "records": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
         "session": "s-abc", "landed_trailer": "Onevcs-Landed-Commit:", "asking": "host"},
 "verdict": {"retirement": {"class": "keep", "reason": "unmerged-unique-commits",
                            "cause": null,
                            "identity": "github.com/acme/project",
                            "branch": "feature/unfinished",
                            "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
                            "base": "main", "proof": null, "content_free_commits": [],
                            "superseded_by": null, "differing_paths": ["src/lib.rs"],
                            "holders": [{"kind": "checkout",
                                         "location": "/home/me/src/project"}]},
             "reached": "concluded", "consulted": true,
             "host": {"merged": {"answered": null}, "open": {"answered": "open"}}}}
```

`asking` is `host` or `records`; `consulted` is whether the derivation came to ask the
host about the change request, which a pass reusing the verdict asks again; each host
answer is `"not-asked"`, `{"answered": ...}` — `{"commit": sha, "head": sha}` or `null`,
and `open` or `not-open` — or `"failed"`, which no reusable record holds.

**What a reused verdict may skip: only the derivation** — the ancestry, landing and
content proofs. These are evaluated fresh on every pass and are never part of what a
record answers: live holders (`held-by-live-session`), exclusions (`excluded`),
checked-out and dirty worktrees (`checked-out`, `dirty-worktree`), and the pre-deletion
re-read, the compare-and-delete and the push under a lease.

**When a verdict is derived again.** When any key input differs; when the record is
missing, unreadable, malformed, of another format version, or written by another `onevcs`
version; and when any key input cannot be read on this pass — a copy's tip, the origin's
listing, a stream file or a line of one, the host's answer. Unreadable is never
unchanged. A verdict whose own derivation met an unreadable input — `keep` / `unknown`, or
a host that could not be asked — is not recorded as reusable.

**Where records are stored, and how that coexists.** `$ONEVCS_HOME/verdicts/`, one JSON
file per identity and branch, named by a digest of the two. Each is written whole to a
temporary file beside it and renamed into place, so a sweep and an engine's idle pass
running at once never leave a torn record: the last writer's is the one there, and each
writer's is a correct derivation under its own key. A record that cannot be written costs
only its reuse — the pass completes and says so on stderr. A pass removes the record of a
branch it retired, and of a candidate no copy holds any more; a stale record never
decides anything, because its key cannot match. **Nothing else under the state root
moves:** `registry.json` stays at version 6 and session records at version 3, and no
stream event kind is added — so a build that predates `verdicts/`, every linked copy a
live engine carries included, never reads it, and adopting this release migrates nothing.
`compat/tests/verdicts.rs` holds the pinned 0.32.2 to operating over a state root holding
records, and holds 0.13.0 — which already refuses a version 6 registry — to giving every
answer, that refusal included, byte for byte as it gave it before a pass wrote them.

**A merge the host reported is settled, and is never asked about again.** Where this
host's own records hold the landing of the branch's change request with the head the host
merged — written from the host's answer, by a publication or as a late merge — the
derivation takes the merge from that record whether or not every copy is covered by it. A
copy that went on past the merged head is left to the proofs, and kept, exactly as asking
would have left it; a late merge is recorded once however many times a pass classifies
its branch.

**The origin is read in bulk.** A census that reaches the origin reads its branches once
per identity with one `git ls-remote --heads origin`, and answers every origin tip and the
base's tip from that listing. A listing that fails leaves every branch of the identity
`keep` / `unknown` and derives nothing. The one per-ref read left is the one immediately
before a deletion.

**No question is asked twice in one pass.** Within a pass, no commit-existence question
(`git cat-file -e`) and no ancestry question (`git merge-base --is-ancestor`) about one
repository's objects is asked twice: the answers are remembered for the pass, and a
repository that did not hold a commit is asked again only after the pass has written
something — a fetch is what brings one, and a deletion is the only other write it makes.

**What the report says.** Every examined entry of `RetirementPassReport` carries
`derivation`: `derived` where this pass decided it — its proofs were run, or a check made
fresh decided it before any proof was needed — and `reused` where the proofs were answered
by the recorded verdict. It is serialized under that name with those two values in
`onevcs retire-finished --json` and on every `finished-branches` entry of `onevcs sweep
--format json`, and `onevcs retire --json` and `reclaim --json` carry it as `derived`.

```rust
pub enum Derivation { Derived, Reused }
impl Derivation { pub fn as_str(self) -> &'static str; }

// `Retired` gains one member, and nothing else about it moves:
//   Retired   pub derivation: Derivation   // `derived` where a document omits it
```

```json
{"class": "keep", "reason": "unmerged-unique-commits", "cause": null,
 "identity": "github.com/acme/project", "branch": "feature/unfinished",
 "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c", "base": "main", "proof": null,
 "content_free_commits": [], "superseded_by": null, "differing_paths": ["src/lib.rs"],
 "holders": [{"kind": "checkout", "location": "/home/me/src/project"}],
 "outcome": "kept", "deleted": [], "failed": [], "slots_returned": [],
 "run_roots_removed": [], "sessions_closed": [], "derivation": "reused"}
```

### A branch is merged only on its own repository's change request

Branch-keyed verbs wrote one stream per branch *name*, with no identity on its events, and
the finished-branches pass took the newest `change-opened` and landing across it. So every
repository that published one branch name shared one change request: the pass asked each
identity's own host about another repository's number, recorded that repository's merge as
this one's landing, and then retired branches whose own change requests were still open —
closing every one of them unmerged. **A branch is now proved merged only from its own
repository's change request, merged at a head that carries the branch's content; a branch
whose change request is open, or was closed without merging, is kept.** This amendment is
the one source of the rules below, which `onepipeline` and `ai-orchestrator` restate.

**Record scoping.** A record read for identity `I` and branch `B` counts only if its event
carries `I` as `labels.identity`, or carries no identity and every change-request URL it
names is in `I`'s repository (host, owner and name equal to `I`'s key). Scoping is per
event, not per stream: in a legacy shared stream, `I` reads its own `change-opened` and
landing, never the newest one across all identities. An event naming another repository's
change request contributes nothing for `I`. An unlabelled legacy event that names no
change-request URL identifying a repository — a push, a fetch, a gate run — is not
attributable to any identity, so it supplies no identity-specific proof — no pushed head,
landing or change request — for anyone; it may still be read for what is not proof. Streams
already on disk are read under this rule and never rewritten.

**New writes.** Every event `publish-branch`, `recover` and `preserve` write carries the
identity key as `labels.identity` — the label session streams already carry — and so does
a landing recorded after the fact onto the stream that opened its change request. Stream
tokens and file names are unchanged.

**Merged proof.** `merged-change-request` holds only when (a) the change request's URL is
in the branch's own identity, (b) the host, asked about that repository, reports it
merged, and (c) the head the host reports for that change request — `headRefOid`, read in
the same `gh pr view` as the merge — equals or descends from the branch's tip less its
content-free tail. A landing this host recorded counts in place of asking only when that
record was written from such a host report for the same identity and change request and
itself carries the reported head, and that head passes (c). A landing record carrying no
reported head — every landing written before this amendment — or one naming another
repository's change request proves nothing, and the host is asked instead; an open or
closed-unmerged answer then keeps the branch. The host is never asked about a change
request outside the identity's repository, and a late merge is never recorded for one, or
for one whose reported head does not carry the branch's content. A merge whose head does
not carry the branch leaves it to the other proofs, which keep it while it holds work.
Because nothing the base's history says is asked before the host any more, the unknown
cause's `open-change` operation is no longer produced; a document carrying it still
reads.

The landing record gains one field, written only where a host report carried it:
`change-merged` gains `head`, the head the host reported merging.

```json
{"url": "https://github.com/acme/project/pull/12",
 "sha": "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c",
 "head": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
 "landed_at": "2026-10-12T11:28:05.000Z",
 "landing": "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c"}
```

`RemoteHost` gains one defaulted method and the type it answers. The default is the
refusal every additive method has, which a retirement reads as a question nobody answered
— so a host written before this method keeps every branch whose change request it is asked
about:

```rust
pub trait RemoteHost {                                 // beside merged_at:
    fn merged_head(&self, cr: &ChangeRequest) -> Result<Option<MergedChange>>;  // default: NotImplemented
}
pub struct MergedChange {                              // onevcs::MergedChange, from the crate root
    pub commit: Sha,                                   // the commit the base reached
    pub head: Sha,                                     // the head the host merged it from
}
```

`GitHub` answers it from `gh pr view --json state,mergeCommit,headRefOid` — one request,
the one `merged_at` makes with the head beside it.

**Readers of a landing.** `status`, `recoverable` and release correlation apply record
scoping too, and a landing record carrying no reported head counts for them only if the
landing commit it records is reachable from that identity's own base, decided by a
memoized local ancestry check and never by a host request. A genuine landing recorded
before this amendment, whose squash commit is on its base, still reads landed; a landing
that names the identity's own change request while recording another repository's merge
commit reads as no landing for anyone.

**History matching is corroboration only.** A change request's number in the base's
history never proves a branch merged, and never stands in for the host's answer or skips
asking it: no `(#N)` subject, merge subject or URL in a commit message can make a branch
retirable. Where it is still consulted — the landing tier `change-request`, and a
supersession whose landing is a change request — it is held to the identity's own
repository and to GitHub's own merge spellings: a squash subject ending in `(#N)`, or
`Merge pull request #N from <owner>/<branch>` naming the branch. A number in a body, a URL
quoted anywhere, or a number under another repository's URL is not read.

**Keep reasons.** An open change request keeps the branch as `open-change-request`, as
before. A change request closed without merging keeps it under a new keep reason,
`KeepReason::ClosedChangeRequest`, travelling as `closed-change-request`. Once either
applies nothing is deleted. `onevcs reclaim --discard` is unchanged: it still names one
branch, and refuses both reasons.

```rust
pub enum KeepReason { /* every reason above, and: */ ClosedChangeRequest }
```

Adding a variant to the exhaustive `KeepReason` is a break of the public surface, released
as a pre-1.0 minor.

**Nothing an earlier build decided is reused.** The verdict record moves to format `2`
(above), and every document under `cache/recoverable/v1/` moves to a version of its own
that no earlier build wrote, so no verdict and no recovery cache entry computed before this
amendment is served by a build carrying it.

### Every change request is a draft while its checks run, and green decides whether it is lifted

**Recorded as the user's ruling, relayed by the manager** (plan project
`authoring:draft-pr-lifecycle`, contracts C1–C5, fixed for the run). A change request's
draft/ready state is to tell the people who see it the truth: a draft is work that may
still change or that its own user has not vetted, and ready is green and good to merge or
review. So every change request a lifecycle publication opens under `change-auto`,
`change-direct` or `change-open` starts as a **draft** while its required checks run, and
once they settle it is lifted to ready or kept a draft by the identity's `publication` and
`approvals`. Five sentences of earlier amendments are superseded and are marked where they
stand: "`change-open` is the stated exception"; "A publication carrying no `DraftReason` is
what lifts the draft" and, with it, the reading that a reasonless publication opens an
ordinary change request and never drafts; the held-draft amendment's statement that a
reasonless publication over a held draft lifts it on the spot; and the no-verdict
amendment's "every other completed conclusion that is not green remains red", as it bore on
`skipped`. The approved text below the rule is unedited.

**The rule.**

| Checks on the draft | Policy | Result |
| --- | --- | --- |
| green | `change-auto` | lift to ready, **then** arm the host's merge, watch → `Merged` |
| green | `change-direct` | lift to ready, **then** merge → `Merged` |
| green | `change-open` + `approvals: none` | lift to ready, stop → `ChangeOpen` |
| green | `change-open` + `approvals: required` | stay a draft → `ChangeReviewDraft(Url)` |
| red | any | stay a draft → `ChecksFailed` |
| bound elapsed | any | stay a draft → `ChecksUnsettled` |

`change-direct` with `approvals: required` is already refused where the rules file is
loaded, so it has one row. `local-direct` opens no change request and is untouched,
including its refusal of a draft reason by name.

**C1 — `drafts:` in the rules file.** Every rule and `default:` may carry an optional
`drafts:` mapping with two optional booleans, `disabled` (shipped default `false`) and
`warn_on_early_lift` (shipped default `true`). Each key falls back on its own: the matched
rule's, then `default:`'s, then the shipped default — as `publication` and `approvals`
fall back. An unknown key inside `drafts:`, or a value that is not a boolean, is refused by
name where the file is loaded; a `drafts:` set to null reads as absent. It is admitted at rules-file version 3 and later **with no
version bump**: the rules file declares no `deny_unknown_fields`, so an older onevcs
sharing the host ignores the block and opens ready change requests, which is exactly the
pre-draft behaviour; a file declaring version 1 or 2 and naming `drafts:` is refused by
name, as a `trailer_prefix` at version 1 is. `publication` and `approvals` stay the whole
routing: what a green draft does is derived from them and is never a key. `drafts:
{disabled: true}` opens change requests ready, exactly as before, while an explicit `held`
or `awaiting-release` draft keeps working.

```yaml
default:
  publication: change-open
  approvals: required
  drafts: {warn_on_early_lift: false}
rules:
  - match: {host: github.com, owner: acme-corp, name: legacy}
    drafts: {disabled: true}
```

`onevcs rules check <repo>` prints, beside the policy, three lines — each with the layer
that decided it:

```text
drafts: on (from the shipped default)
green draft: keep for review (from publication change-open and approvals required)
early-lift warning: off (from the default)
```

`drafts:` is `on` or `off`; `green draft:` is `lift`, `keep for review`, or `not
applicable` — for `local-direct`, which opens no change request, and for any policy while
the lifecycle is off, where the line says so; `early-lift warning:` is `on` or `off`. The
command has no `--json`. `ResolvedPolicy`, which `rules check`, `register` and `repos`
render, carries the same four values.

```rust
// onevcs::rules
#[serde(deny_unknown_fields)]
pub struct Drafts { pub disabled: Option<bool>, pub warn_on_early_lift: Option<bool> }
//   Rule     pub drafts: Option<Drafts>     // omitted when absent
//   Policy   pub drafts: Option<Drafts>     // omitted when absent

// onevcs::ResolvedPolicy gains, each beside the layer that decided it:
//   pub drafts_disabled: bool,     pub drafts_disabled_from: String,
//   pub warn_on_early_lift: bool,  pub warn_on_early_lift_from: String,
```

**C2 — the publication lifecycle.**

- A publication carrying **no** draft reason that opens a change request, the lifecycle
  on, opens it as a draft — `ChangeSpec` gains `draft_awaiting_checks: bool`, defaulted
  and omitted when false, which `GitHub::open_change` passes as `--draft` — and records
  `change-drafted` with `kind: "awaiting-checks"`. `DraftReason`, the caller's request type,
  is **not** widened: awaiting checks is what a caller gets by asking for no draft. Whether
  the host honoured the request is asked (`is_draft`) rather than assumed, so a host written
  before the field opens it ready and it is watched as a ready change.
- All three change policies watch the pushed commit's required checks to the existing
  bound. `change-open` takes no merge-queue turn, since it asks for no merge; `change-auto`
  and `change-direct` keep theirs exactly as before.
- The lift comes **before** the merge is armed (`change-auto`) or asked for
  (`change-direct`). GitHub's constraint is exact: a draft pull request cannot be merged —
  the merge is refused with *"Pull Request is still a draft"* (REST `405`, and the
  `mergePullRequest` mutation likewise) — and auto-merge cannot be enabled on one
  (`enablePullRequestAutoMerge` refuses a draft), so the only order that lands is
  `markPullRequestReadyForReview` (`gh pr ready`) first.
- A publication carrying a `Held` or `AwaitingRelease` reason ends `ChangeDraft` exactly as
  before, and is never watched into a lift, under any `drafts` setting.
- A reasonless publication **adopting** a draft — held, awaiting-release, or
  awaiting-checks from an earlier run — no longer lifts it on the spot: it records
  `change-drafted` with `kind: "awaiting-checks"` and follows the table. Under `drafts:
  {disabled: true}` it lifts at once, as before. So a worker's own `--draft` change on a
  `change-open` identity whose approvals are required stays a draft when green.
- **Lifting is one-way.** Adopting a change the host holds ready never asks the host to
  re-draft it and records no `change-drafted`; green then reads as a ready change, so
  `change-open` with approvals required ends `ChangeOpen`.
- **No required check declared** — the host's complete, empty answer: `required_checks_on`
  complete and naming nothing, or a complete rollup reporting checks of which none is
  required, which is what the base's rulesets and classic protection naming nothing say —
  is green at once: no grace wait and no warning. An incomplete, unknown or unreadable
  answer is never read as "none".
- **Draft-skipping CI.** While the change is a draft, a required check that is **absent**,
  or **skipped and awaiting the run a lift starts** (*A skipped required check settles as the
  host counts it*, below), has not run; any other skipped required check is satisfied. If none of the required checks has run when the grace window
  `ONEVCS_DRAFT_CHECKS_GRACE_SECONDS` elapses — it defaults to **120 seconds**, and is
  validated like `ONEVCS_CHECKS_POLL_SECONDS` and `ONEVCS_CHECKS_TIMEOUT_SECONDS`, a finite
  number of seconds above zero, before anything is pushed — and nothing on the pushed head
  is still running (the condition *A draft is lifted early only when nothing on its head is
  still running*, below, adds), the draft is lifted,
  `draft-lifted` and `draft-lifted-early` are recorded, one warning line is printed on
  stderr unless `warn_on_early_lift` is false, and the watch goes on. Two further cases
  are **the manager's rulings on this amendment**, accepted as part of C2 rather than read
  out of its first text:
  - *Partial draft-skipping CI.* Where some required checks are satisfied on the draft
    and the rest have not run, the draft is lifted early at the grace
    window as well — the user's lift-and-warn ruling applied to a repository whose CI skips
    only some checks on drafts — with the same warning line, `draft-lifted-early` event and
    `warn_on_early_lift` suppression. A pending or failed required check never triggers an
    early lift.
  - *An unreadable requirement.* Where the host will not say what it requires — a refused
    or incomplete `required_checks_on` — the draft is not green at once, since that answer
    is not "none": it waits the grace window and then reads the host's own per-check
    `required` marking, the way a ready change's watch already does. If checks ran on it
    and none awaits the run a lift starts it is then judged by that marking; if nothing ran,
    or something awaits that run, it is lifted early, since a draft that is never lifted is never verified.
    The host's merge path still rules on any merge. **The record says so**: a settlement
    read from the host's marking because the declaration could not be read never reads as
    an ordinary complete answer — its `checks-settled` carries `requirement: {read_from:
    "host-marking", because}`, naming what could not be read, and one warning line on
    stderr says the same.

  Once lifted early, the change is a ready change: green ends `Merged` (`change-auto`, `change-direct`) or
  `ChangeOpen` (`change-open`, either approvals — the one case a team change is ready before
  green, which the user accepted), and red or the bound end `ChecksFailed` /
  `ChecksUnsettled` with the change ready.
- **After an early lift**, a draft-era `skipped` that awaits the run a lift starts is not a
  verdict: the watch needs a run the host attached after the lift, and if none of the required checks has one within the
  grace window, with nothing on the pushed head still running (the same amendment below),
  it ends `ChecksUnsettled` with a reason saying the required checks did not re-run after
  the lift, and what to do: run the required checks on drafts, whose results attach to the
  head commit so a workflow that runs on drafts needs no `ready_for_review` trigger — only a
  workflow that skips its required jobs on drafts needs that trigger, at one more run per
  lift. It never merges on a draft-era skip that awaits such a run. Once a
  post-lift run exists the ordinary rules apply, under which a post-lift `skipped` satisfies
  the watch and is recorded as `passed-with-skipped`, never as passed.

  *How a post-lift run is told from a draft-era one* is **the manager's ruling on this
  amendment**: by the run's own identity as the host reports it, **never by comparing
  conclusion values** — a re-run a workflow starts on `ready_for_review` can conclude
  `skipped` exactly as the draft's run did, and it is still a run. The identity is the run's
  start, which `Check` carries as one additive, defaulted field:

```rust
pub struct Check {                       // beside head and url:
    pub started_at: Option<String>,      // when the host says this run started
}
```

  It is the host's own spelling — GitHub's rollup `startedAt`, an Actions job's
  `started_at` — carried as an opaque token that is compared for equality and never parsed
  or ordered, so no two clocks ever meet in it; GitHub's zero time for a queued run that
  has not started reads as `None`, since every queued run shares it. It is omitted when
  `None`, and a check an earlier build serialized still reads, as one whose start that
  build never recorded. `RemoteHost` is not widened. After an early lift a check is a run
  the host attached since when the draft never reported that check, or when it reports a
  `started_at` that no draft-era run of that check reported — whether it is running or has
  settled: a status is no more a run's identity than a conclusion is. A check reporting the
  draft's start, or no start at all, is the draft's run still standing — the side a wrong
  answer must fall on, since a draft-era skip read as a verdict is a merge nothing
  verified. So a re-run queued without a start counts once the host reports that it has
  started.
- `publish-branch` and `recover` take the same lifecycle; both reach it through the one
  publication path.

**C3 — the new ending.** `PublishOutcome::ChangeReviewDraft(Url)`, serialized
`change-review-draft`, whose `describe()` says the change request's checks are green and it
is kept as a draft for its user's review. Its own case, not a shade of `ChangeDraft` or
`ChangeOpen`, for the reason `ChangeDraft` is its own: a consumer acts on the difference.
The session record closes on it, as on every ending but a `Held` draft: the work is done.
`FailureKind` does not change.

**C4 — event kinds, `review` phase.**

Event kinds added: `draft-lifted-early`, `draft-kept-for-review`, `checks-settled`.

- `change-drafted` — its `kind` admits `awaiting-checks`, whose payload is `{url, id, base,
  kind}`.
- `draft-kept-for-review` — `{url, id, base}`, when green checks leave a `change-open`
  change whose approvals are required a draft.
- `draft-lifted-early` — `{url, id, base, awaited, grace_seconds, warned}`: `awaited` the
  required check names that had not run, and `warned` false when `warn_on_early_lift`
  suppressed the stderr line. Emitted beside `draft-lifted`, which keeps being emitted for
  every lift.
- `checks-settled` — `{url, id, head, verdict, skipped}`, recorded once per watch when its
  required checks stop blocking: `verdict` is `passed` or `passed-with-skipped`, and
  `skipped` the required check names that concluded skipped, empty for `passed`. So a
  publication's record says it passed with skipped required checks rather than plain green.
  Where the draft's requirement was read from the host's own per-check marking because
  its declaration could not be read, the payload also carries `requirement` — `{read_from:
  "host-marking", because}` — per the manager's ruling above; every other settlement omits
  it, so its payload is the five fields named here.

**C5 — `skipped` is its own check state** (the user's ruling, relayed by the manager).
Every check is classified into exactly one state, and a skipped check is **never
classified or reported as passed**: `Check::green` and `Check::red` and every rendering
follow `Check::state()`, the one classifier.

```rust
// onevcs::host, exported from the crate root. Serialized kebab-case.
pub enum CheckState { Passed, Failed, Skipped, Pending, NoVerdict }
impl Check { pub fn state(&self) -> CheckState; }
// passed: success, neutral · skipped: skipped · no-verdict: cancelled, stale ·
// pending: not yet settled · failed: every other settled conclusion
```

The `change-check` payload carries `name`, `required`, `status`, `from_status`,
`conclusion`, and `state`, retaining their existing names, types, and meanings. It also
carries `started_at` and `completed_at`, each a string (RFC 3339, UTC) or `null`:
`started_at` is when the host says the check started, or `null` while queued or when
the host reports no start; `completed_at` is when the host says it completed, or
`null` until it has or when the host cannot report it. Hosts that cannot say answer
`null` independently for each field. A change in `completed_at` alone emits no extra
record beyond the state changes the watch already reports. These additive payload
fields retain the event envelope's `v: 1`.

The watch journey holds its completed payload and current fixture to this example:

<!-- change-check-payload -->
```json
{"name":"gate","required":true,"status":"completed","from_status":"in_progress",
 "conclusion":"success","state":"passed","started_at":"2026-09-30T12:01:00Z",
 "completed_at":"2026-09-30T12:02:00Z",
 "url":"https://github.com/acme-corp/hosted/actions/runs/1/job/1"}
```

It surfaces in three places. The `change-check` event's payload carries `state` beside the
host's raw `status` and `conclusion`. `checks-settled`, above. And `onevcs status` — the
read `just work-status` renders — shows each check's state, in its human rendering and in
its `--json`, whose report version is **10**: every check carries `state`, and
`publication.draft` may be `{"kind": "awaiting-checks"}`. What the watch does with
`skipped` is one rule on the new state: a skipped required check satisfies the watch, as it
satisfies the host's own merge path, and the watch records `checks-settled` with `verdict:
"passed-with-skipped"` — except where a draft's lift runs its workflow again (*A skipped
required check settles as the host counts it*, below).

**The testing crate follows.** `onevcs-testing`'s repository-side publication and its host
implement the same lifecycle — drafts by default, the watch for all three change policies,
and the lift before any merge. The host refuses to arm or perform a merge on a change it
holds as a draft, and a journey can seed checks that register only after a lift
(`HostState::checks_after_lift`, each told from the draft's run by a `started_at` of its
own), checks concluded `skipped` on the draft, and a repository
declaring no required check (`HostState::required_checks`), so a consumer can drive every
row of the table. Its repository side takes the policy's other two fields from
`VcsState::approvals` and `VcsState::drafts`. It has no clock, so each phase of its watch is
one reading of the host: a reading that has not settled is the bound elapsing, and a draft
none of whose required checks has run is the grace window elapsing. With the lifecycle off,
its `change-auto` arms the merge on a ready change without watching first, as the real one
does, and refuses a required check that has already concluded red before arming, as the
real merge watch does. Its state document is version 14.

### A continued branch whose base conflicts with it opens with the merge left for the session

**Recorded as the user's ruling, relayed by the manager** (plan node
`onevcs-open-conflicted`, the contract fixed for the run and shared with onepipeline's
next node). A merge conflict is always handed back to the worker to resolve. Until this
amendment a session continuing a branch whose base had moved to conflict with it was
refused as a `sync-conflict`, with the merge aborted, and the only way on was a person
merging the two by hand outside the run — which no manager may do and no judge reviewed.
The worker knows what its branch meant, and its own checks and judge are what should
review the resolution. So **leaving the conflict in place is the default**, and the old
refusal is what a caller asks for by name. This changes every caller's default, and is
released as a breaking change.

**The open.** By default a conflicted continuation keeps the merge in progress — git's
`MERGE_HEAD` naming the base, the unmerged index entries, and git's markers in the
worktree — and nothing is committed. The session opens, is recorded and is held like any
other, and `Session::conflict` says what it opened over. A continuation that merges
cleanly is unchanged and carries no `conflict`. `SessionRequest::refuse_conflicts: true`
keeps the earlier behaviour byte for byte: the merge is aborted where it was attempted,
`Error::SyncConflict` is returned (exit `3`), the branch is untouched, no holder is
recorded, and the reason is the one it always was. A pin that *resumes* an open session
still mid-merge is handed back over that merge, never committed on the way: its
`conflict` names the paths still unmerged, and is absent once every one of them is
staged — the merge is then still in progress, and publication still refuses it. With
`refuse_conflicts: true` such a resume is refused, touching nothing.

```rust
// Two declared types gain one field each, and one type is added beside them:
//   SessionRequest  pub refuse_conflicts: bool            // serde default false; omitted when false
//   Session         pub conflict: Option<OpenConflict>    // serde default None; omitted when None

pub struct OpenConflict {            // onevcs::OpenConflict, re-exported from the crate root
    pub paths: Vec<String>,          // the unmerged paths, as git lists them; never empty
    pub base_commit: String,         // the full sha of the integration target that was merged
    pub branch_tip: String,          // the full sha the branch stood at before the merge
}
```

**The command line.** `session open` gains `--refuse-conflicts`, which sets the request
field. Without it a conflicted open exits `0` and prints the `Session` on stdout as it
always did, now carrying the object below, and says on stderr in one line that the
session opened with a merge in progress.

```
onevcs session open REPO [--branch B] [--branch-name N] [--branch-prefix P] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--label KEY=VALUE]... [--refuse-conflicts] [--caller-merges-base] [--worktree-of TOKEN] [--sealed-root DIR] [--from-bundle PATH]
```

```json
{"token": "s-7f3a", "worktree": "/run/onevcs/s-7f3a/worktree", "branch": "feature/two-minds", "base": "main",
 "conflict": {"paths": ["a.txt", "b.txt"], "base_commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "branch_tip": "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"}}
```

Event kinds added: none.

One existing kind gains a field: `session-opened` gains `conflict` — the same object
`Session::conflict` carries — written **only** where the session opened over a merge left
in progress, so a session that opened clean writes the payload it always wrote.
`sync-conflict` is not emitted at open: a conflict left for the session is not a refusal.

**Publication refuses an unfinished merge.** Every path that would commit or publish a
worktree refuses one holding `MERGE_HEAD` — **even with every conflict staged and no path
unmerged** — or unmerged paths, as `Error::SyncConflict` (`FailureKind::SyncConflict`,
exit `3`), with a reason naming the unmerged paths and saying the merge must be concluded
first. That is `publish`, `publish-branch` and `recover` on the branch, `preserve`, `session
adopt`, and `Vcs::preserve`: committing such a tree with `git add -A && git commit` would
conclude the merge with the markers in it. Nothing is committed, concluded or pushed by a
refusal. A session concludes the merge in its worktree — resolve, stage, `git commit` —
and publishes as any other, with the base as a parent of its merge commit.

**Teardown abandons an unfinished merge.** Closing a session, returning a pooled slot
(and settling one before the next session takes it), putting a refused swap back, the
retirement pass (`retire`, `reclaim`, `retire-finished`, the pass after a close) and
`onevcs sweep` each abort a merge left in progress in a session's worktree before
anything else touches the tree — the retirement pass only once no live session holds the
branch, and never on a dry run. That discards a resolution nobody committed and keeps
every commit; none of them fails on it, none commits it, and none carries it into the next
session on a slot. A registered checkout is the operator's own and is never touched.

**The testing crate follows.** `onevcs-testing`'s providers construct every `Session` with
`conflict: None` and accept `refuse_conflicts`: a provider has no base to merge into a
continued branch, so every session it opens opens clean and its `session-opened` never
carries the key. A consumer proving the conflicted open drives the real `onevcs`.

### Copies of a continued branch that differ only by clean base merges are not a divergence

A branch name held in more than one place is several copies of the branch, and they are
compared rather than ordered: a continuation (`session open` naming a branch something
already carries) and every verb that lands or reads a branch by name (`publish-branch`,
`recover`, `import` without `--from`, `preserve`) take the copy that carries every other,
comparing the copies in this identity's checkouts and run clones, and a continuation then
compares that copy with origin's. Where no copy carries the rest the branch has
**diverged**, and the call is refused with exit `2`, naming every copy and its commit and
changing nothing.

**One shape is not a divergence.** A copy whose only commits beyond another copy — once the
base's own commits are set aside — are clean merges of base commits is passed over for that
copy. That is what a continuation leaves behind when it merges a moved base and stops while
the work goes on somewhere else, and the base it merged is merged into the copy that is
continued anyway. Every such commit is verified, and the copy is recognised only where all
of them pass:

- it is a merge of exactly two parents, one a commit the base reaches (by this host's
  freshest view of the base, or by the passed-over copy's own checkout's), the other the
  chosen copy's history or another such merge;
- its tree is exactly the tree merging those two parents cleanly writes.

A copy holding any other commit — independent work — or a merge whose tree differs from
the clean merge (a resolution or an edit folded into it) still diverges and is refused as
before. A copy origin already carries is never passed over. For a continuation the copy
passed over is the checkout's and the copy continued is origin's: the session's branch is
written at origin's commit, and the base is then merged into it as for any continuation.

**The passed-over tip is kept.** Before a copy is passed over its commit is written, with
its objects, to `refs/onevcs/passed-over/<branch>/<commit>` in the publication checkout the
call resolved the identity through — the checkout `--repo` names, for a verb that takes
one, and a repository nothing reclaims, unlike a run clone — and the copy itself is left
where it was, never moved or deleted. Copies are compared in search order (the publication
checkout, the other registered checkouts, then the run clones), and each is kept as it is
reached. A copy that cannot be kept is not passed over: the
call is refused naming the fetch that keeps it. The call says on stderr, in one line per
copy, which copy it passed over, at which commit, and the ref that keeps it.

### A moved base is merged only where it is needed, and a check wait that elapses leaves the merge armed

**Recorded as the manager's ruling for plan node `onevcs-base-merge-and-wait`** (the
contract fixed for the run and shared with the engine's link and this host's adoption).
On `change-auto` repositories finished, green change requests sat unmerged for hours:
every continuation after the base moved merged it in and restarted a CI run no branch
protection asked for, and a check wait of an hour gave up on a draft that then had
nothing to lift or merge it, even after every check passed. Two settings, per identity
in the rules file, end both. This changes the default merge behaviour of every
change-request policy and widens `PublishOutcome::Failed`, so it is released as a
breaking change.

**The rules file.** A rule (`Rule`) and `default:` (`Policy`) may each carry two
optional keys, with **no** rules-file `version` bump: the rules file declares no
`deny_unknown_fields`, so an older onevcs (0.13.0 and later) sharing the host ignores
both and behaves as it always did — merging the base, and waiting the process-wide
bound — which `compat/tests/rules.rs` proves against released builds.

```yaml
rules:
  - match: {host: github.com, owner: nickderobertis, name: printobserver}
    publication: change-auto
    approvals: none
    base_merge: on-conflict      # optional: always | on-conflict
    checks:                      # optional mapping; unknown keys inside are refused, as in `drafts:`
      wait_seconds: 7200         # optional; a finite number > 0 and <= 1000000000
default:
  publication: change-open
  approvals: required
  base_merge: always             # optional
  checks: {wait_seconds: 3600}   # optional
```

- `base_merge` resolves the matched rule's, then `default:`'s, then is derived from the
  resolved publication: `local-direct` → `always`; `change-open`, `change-auto`,
  `change-direct` → `on-conflict`. A value that is neither is refused by name.
- `checks.wait_seconds` resolves `ONEVCS_CHECKS_TIMEOUT_SECONDS` (the process-wide
  override, unchanged) → the matched rule's → `default:`'s → 3600. It is the bound the
  whole watch of a change request's checks holds, and it is validated before the push,
  as the environment's bound is. An unknown key inside `checks:`, a `checks:` that is
  neither a mapping nor null, and a wait outside the accepted range are refused by name
  where the file is loaded, naming the key and that range; a `checks:` or `base_merge:`
  set to null reads as absent, so the next layer decides. The accepted range is greater than 0
  and at most 1,000,000,000 seconds (about 31 years): a ceiling chosen so a watch's
  deadline, now plus the wait, is always representable. The same range bounds
  `ONEVCS_CHECKS_TIMEOUT_SECONDS`, which is refused naming itself.
- `onevcs rules check <repo>` prints two more lines, each with its source in the
  existing `(from …)` form; the `publication:` line is unchanged byte for byte, because
  onepipeline's `src/destination.rs` reads it:

```text
base merge: on-conflict (from publication change-auto)
checks wait: 7200 s (from rule 1)
```

The source of `base merge:` is `rule N`, `the default`, or `publication <policy>` where
it was derived; that of `checks wait:` is `ONEVCS_CHECKS_TIMEOUT_SECONDS`, `rule N`,
`the default`, or `the shipped default`.

```rust
// onevcs::rules
#[serde(rename_all = "kebab-case")]
pub enum BaseMerge { Always, OnConflict }
#[serde(deny_unknown_fields)]
pub struct Checks { pub wait_seconds: Option<WaitSeconds> }
pub struct WaitSeconds(f64);        // TryFrom<f64>: finite, above zero, at most 1e9; `get()` reads it
//   Rule     pub base_merge: Option<BaseMerge>, pub checks: Option<Checks>   // omitted when absent
//   Policy   pub base_merge: Option<BaseMerge>, pub checks: Option<Checks>   // omitted when absent

// onevcs::ResolvedPolicy gains, each beside the layer that decided it:
//   pub base_merge: BaseMerge,     pub base_merge_from: String,
//   pub checks_wait: Duration,     pub checks_wait_from: String,
```

**`on-conflict`.** Wherever onevcs proactively merges a moved base into a branch that
already exists — a continued branch at session open, a resumed session, and a
publication's sync before it pushes, `publish-branch` and `recover` included — under `on-conflict` the base is merged
only where (a) `git merge-tree --write-tree <integrated base> <branch tip>` reports a
conflict, and the merge then happens exactly as before: left in progress for the session
under the default, refused `SyncConflict` under `refuse_conflicts`; or (b) the host
requires a branch to be up to date before it merges — GitHub branch protection's
`strict`, read from the rulesets' `strict_required_status_checks_policy` and classic
protection's `strict`, the two sources the declared required checks are read from. Where
that requirement cannot be read, the base is merged, which is the direction that behaves
as before. Otherwise the branch stays at its tip and no merge commit is made. A branch
that already carries its base merges nothing either way. `always` is the behaviour of
every earlier build. A stacked branch whose change below landed is replayed onto the
root as before, whatever `base_merge` says. A resumed session is decided under
`on-conflict` exactly as a continued branch is; under `always` it merges nothing at open,
as before, and the moved base is merged by the publication's sync — the decision it
records is `deferred`. A resumed stacked branch, or one whose base its clone does not
name, is `deferred` under either setting, because whether it is merged or replayed is the
publication's to decide.

The decision and its reason are recorded: `session-opened` gains `base_merge` —
`{decision: "merged" | "skipped" | "deferred", because}` — written for a continued
branch and a resumed session (`deferred` only for a resumed one), never for a session
handed back over the merge it opened with, so a session cut fresh writes the payload it
always wrote; and a publication's sync records
the new `base-merge` event, `{branch, base, decision, because}`, in the `integrate`
phase, before it pushes.

`RemoteHost` gains a defaulted method; its default is the refusal every additive method
has, which a caller reads as "cannot be read" and merges:

```rust
pub trait RemoteHost {                                   // beside required_checks_on:
    fn requires_up_to_date(&self, base: &str) -> Result<bool>;   // default: NotImplemented
    fn allows_auto_merge(&self) -> Result<bool>;                 // default: NotImplemented
}
```

**A check wait that elapses leaves the merge armed.** Under `change-auto` and
`change-direct`, when the wait for the checks elapses with no required check red, and
the change request is still a draft awaiting its checks or is ready and unarmed: if the
repository allows auto-merge — `allows_auto_merge`, GitHub's `autoMergeAllowed`, asked
before anything is changed — onevcs lifts the draft (`gh pr ready`) and arms the host's
merge (`gh pr merge --squash --auto`), which merges only once every required check
passes; records `merge-armed`, `{url, head}`, in the `review` phase; and ends the
publication as the `checks-unsettled` it always was, now marked armed, its reason saying
the merge is armed and lands once the checks pass. A merge `change-auto`'s watch had
already armed is not asked for again, and that ending is marked armed too. A repository
that does not allow auto-merge, or will not say, ends as before — the draft kept,
nothing armed — with the reason naming that. A draft held for a `DraftReason` is never
watched and so never lifted; `change-open` asks for no merge and is unchanged, so a draft
kept for review is never lifted either. That supersedes, for `change-auto` and
`change-direct` only, the "bound elapsed | any | stay a draft → `ChecksUnsettled`" row
of the draft lifecycle's table.

**The exception: a skipped required check that awaits a run.** When
the wait elapses and **any** skipped required check still awaits the run a lift starts (*A
skipped required check settles as the host counts it*, below), the change request is neither
lifted nor armed: the host's auto-merge reads the skip as satisfied, and could merge before
that run replaces it.
The publication ends `checks-unsettled` as before, **without** `armed` and with no
`merge-armed`, and its reason names each such check and why it was awaited. Where
`change-auto`'s merge watch had already armed the host's merge before the wait elapsed,
nothing further is asked of the host, the ending carries no `armed`, and the reason says the
merge that watch armed stands. Any other skipped required check is satisfied and holds
nothing back.

```rust
pub enum PublishOutcome {                // one variant gains one field:
    Failed {
        kind: FailureKind,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retained: Option<Retention>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        armed: Option<ArmedMerge>,       // set only with kind: FailureKind::ChecksUnsettled
    },
    // …every other variant unchanged
}
pub struct ArmedMerge { pub change: Url, pub head: String }   // onevcs::ArmedMerge, from the crate root
```

A later publication of the same session at the same head re-enters the watch over the
armed change rather than opening a second one: it ends `Merged` once the host lands it,
`checks-failed` if a required check goes red, or armed `checks-unsettled` again. The
session record stays open on an armed ending, as on every ending that did not land, and
the branch is handed back as before. A landing the host performs after the watch ended
is recorded by the existing late-merge reconciliation (`status`, `release status`, and
the next publication), as before. On the command line an armed ending exits `1` with its
reason on stderr, as every `checks-unsettled` does, `publish-branch` and `recover`
included.

Event kinds added: `base-merge`, `merge-armed`.

**The testing crate follows.** `onevcs-testing`'s host models all of it:
`HostState::up_to_date_required` answers `requires_up_to_date`,
`HostState::allow_auto_merge` (unset is allowed) answers `allows_auto_merge`, and
`HostState::armed` holds the change requests whose merge is armed, each of which the host
lands once its required checks are green — when a publication watches it, or asks for its
merge again. Its repository side arms on an elapsed watch exactly as above — a reading
that has not settled is the bound elapsing — so a consumer drives an armed change that
later merges, or goes red, by rewriting the host's checks between two publications of
one session. Its providers have no base to merge, so `base_merge` has nothing to decide
there. Its state document is version 22; a version 21 document reads as a host that
requires no up-to-date branch, allows auto-merge and holds nothing armed.

### A draft is lifted early only when nothing on its head is still running

**Recorded as the manager's ruling for plan node `onevcs-draft-hold`** (the contract fixed
for the run and restated by `engine-links-draft-hold`, `ui-links-draft-hold` and
`adopt-draft-hold`). The early lift of the draft lifecycle above read "a required check is
absent or `skipped` and none is pending" as "this repository's CI skips drafts". A common
CI shape reads the same way on a repository that skips nothing: the required check is an
aggregate job gated by `needs:` on the rest of the workflow, and GitHub creates that job's
check run only once its prerequisites finish, so for most of the run the required check is
absent while nothing *required* is pending. Every such draft was lifted a few minutes into
its CI — reading as ready while unverified, and, wherever the workflow also triggered on
`ready_for_review`, cancelling the running CI and starting it again. The same reading after
the lift ended a publication `checks-unsettled` while the draft's own run was still going.

**The early lift.** Beyond the conditions above — the grace window elapsed, no required
check red, pending or without a verdict, and some required check absent or awaiting the run
a lift starts — a draft is lifted early only when nothing on its pushed head is still running:

- **(a)** no check the host reports about the pushed commit, required or not, has not
  completed — an Actions job, a check run an external app posted, a commit status still
  `pending`. This is the host's existing check read and costs no new request. GitHub's
  rollup reports a commit status as a `StatusContext`, which `GitHub` now reads as the check
  it stands for, by its `context`: `PENDING` or `EXPECTED` is running, and `SUCCESS`,
  `FAILURE` or `ERROR` is completed with that conclusion (`ERROR` red); a state none of
  those is refused. A change request carrying a commit status was unreadable before;
- **(b)** only where (a) finds nothing in progress at the moment an early lift would
  otherwise happen, the watch asks `RemoteHost::head_activity`, and an answer naming work
  in progress holds the lift for that poll. This closes the gap between the last `needs:`
  prerequisite finishing and the aggregate's check run appearing. An `Err` — not
  implemented, refused, unreadable — or an answer about a commit other than the pushed one
  is no answer: the decision falls back to (a) alone. (b) is never asked on a poll where
  (a) already shows work in progress, nor before the grace window has elapsed.

A non-empty `head_activity` answer is **reused for up to 300 seconds** from when it was read
(`DEFAULT_HEAD_ACTIVITY_REUSE_SECONDS`, beside `DEFAULT_DRAFT_GRACE_SECONDS`; it is ten
polls, so it scales with `ONEVCS_CHECKS_POLL_SECONDS`), and asked again only after that,
because a workflow run between jobs or an app that keeps its suite open can show work in
progress with no incomplete check for the whole watch. An empty answer, an `Err`, or an
answer about another commit is never reused. So a draft-skipping repository is still lifted
at the grace window as soon as its first read says idle; once work really finishes, an
early lift or the after-lift ending below may come up to 300 seconds later than per-poll
reads would give. A lift on green is never held by it: green is decided from the check read
on every poll. One reused answer serves both decisions of one publication.

**After an early lift**, the "did not re-run" ending also needs nothing in progress on the
pushed head, by the same (a) and (b) under the same reuse: every check the host reports on
the head has completed, and `head_activity` does not name work in progress (an `Err` or an
other-commit answer falls back to (a)). While either shows work in progress the watch goes
on waiting, bounded as always by the check wait. A required check the still-running
workflow creates later was absent from the draft-era snapshot, so it is a post-lift run and
settles the watch by the ordinary rule. With nothing in progress and no post-lift run, the
ending still fires, with the reworded reason below.

**Unchanged.** The grace window, every `drafts:` rules key and every event payload are
unchanged; no event kind, payload field or rules-file key is added. A repository whose
required jobs await the run a lift starts, or where nothing runs at all, is still lifted
early at the grace window with the same `draft-lifted`/`draft-lifted-early` records and the
same warning under `drafts.warn_on_early_lift`. A red required check still fails at once, a
pending required check still never triggers a lift, and the "nothing required" and
"requirement unreadable" rows, `settle_ready`, and the elapsed wait's arming are as they
were. **The known limit**: an external app that has posted nothing at all by the grace
window — no check run, no suite with a check run — with nothing else in progress, is still
read as draft-skipping.

`RemoteHost` gains one defaulted method and the type it answers, exported from the crate
root beside `ChangeChecks`. The default is the refusal every additive method has, and a
watch reads that refusal as no answer, never as "idle":

```rust
pub trait RemoteHost {                                 // beside reopen_change:
    fn head_activity(&self, cr: &ChangeRequest) -> Result<HeadActivity>;  // default: NotImplemented
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadActivity {                              // onevcs::HeadActivity, from the crate root
    pub head: Sha,                 // the commit the host answered about, off its own records
    pub in_progress: Vec<String>,  // the host's name for each piece of work still in progress
    pub complete: bool,            // false: only GitHub Actions' workflow runs were consulted
}
```

A draft's watch asks it about the change request at the commit it pushed (`cr.head_sha` is
that commit). `GitHub` answers from two REST reads about that commit:
`repos/{repo}/actions/runs?head_sha=` — a workflow run is in progress while its `status` is
anything but `completed` — and `repos/{repo}/commits/{sha}/check-suites` — a suite is in
progress while it is not `completed` and its `latest_check_runs_count` is above zero. A
suite with no check run is ignored, because GitHub leaves an installed app's empty `queued`
suite on every commit for ever. `head` is read off the returned records' own `head_sha`
(the commit asked about where none is listed). A credential refused the check suites
answers from the workflow runs with `complete: false`; one refused both is an `Err`.

**The guidance.** Wherever onevcs advises on CI that does not run a draft's required checks
— the early-lift warning, the after-lift `checks-unsettled` reason, and the lifecycle text
above — it leads with the fix and offers the trigger only where it helps: *run the required
checks on drafts*, and onevcs then keeps the change a draft until they are green; check
results attach to the head commit, so a workflow that runs on drafts needs **no**
`ready_for_review` trigger, and adding one only starts a second full run on every lift;
only a workflow that skips its required jobs on drafts needs `ready_for_review` to run them
after a lift, at the cost of one more run per lift.

Event kinds added: none.

**The testing crate follows.** `onevcs-testing`'s host answers `head_activity` from
`HostState::head_activity` — per change request, one scripted answer per call, the last
answering every call after it: work named on the commit asked about (optionally
incomplete), an answer about another commit, or a refusal — and an unscripted change
request answers, completely, that nothing is running on the commit it was asked about.
`HostState::check_readings` and `HostState::check_readings_after_lift` script the checks
each reading reports in turn, before and after the lift, so a journey drives a watch poll
by poll on both sides of a lift that happens on a clock. Its repository side holds its one-reading
watch to the same (a) and (b) at its early lift and its after-lift ending. Its state
document is version 23; a version 22 document reads as a host whose checks hold still
between readings and that reports nothing running beyond them.

### A skipped required check settles as the host counts it

**Recorded from onevcs#831: the user's ruling**, relayed by the manager. GitHub counts a
skipped required check as satisfied, and onevcs takes that verdict. Once every required check
on the pushed head has passed or is skipped, the change settles as `passed-with-skipped`,
naming the skipped ones, and follows its policy — a draft as much as a ready change, with no
grace window waited out and no early lift. onevcs does not work out why a check was skipped:
a path filter, the repository's own script and a condition on the change being a draft all
settle alike. A required check that never reported, or that failed, blocks as before.

**One case waits.** Where the workflow behind a draft's skipped required check runs on
`ready_for_review`, lifting the draft starts a run whose verdict replaces the skip. That check
has not run: the draft is lifted early at the grace window, and the watch settles on the run
the lift starts, told from the draft's by its start. The draft's own skip never settles it,
however soon after the lift the host is read. Where the host cannot say whether the workflow
runs again — its file cannot be read, or no GitHub Actions run is behind the check — the
watch waits in the same way. Either ending names the check and why it was awaited: the "did
not re-run" one, and the elapsed wait's, which then arms nothing.

**Decided per workflow, never per name.** Several workflows can report one check name. A skip
that awaits a run is answered only by a run of its own workflow: one the lift started, or one
that did not skip the check. So a name two workflows skipped waits until each one's run is
there, and one workflow's pass does not settle a check another has still to run. Where the
host has no way to say which workflow a run came from — it does not implement the read, or
the check is not an Actions run — a new run of that name answers the name's only draft-era
skip; several skips of it go on waiting, and the ending says why. A read the host does
support but that failed is not that case: the name goes on waiting whatever ran, and a read
the host did not answer is asked again on a later poll, so an outage never decides which
workflow answered. A refusal is an answer, kept for the publication.

A change request a publication finds already ready is read as the host counts it, a skip
included: the publication lifted nothing, so no run of its making is coming. Only its elapsed
wait asks whether a skip awaits a run, before it arms a merge over one.

```rust
pub trait RemoteHost {                                 // beside head_activity:
    fn reruns_on_ready(&self, cr: &ChangeRequest, check: &Check) -> Result<bool>;  // default: NotImplemented
    fn same_workflow(&self, cr: &ChangeRequest, one: &Check, other: &Check) -> Result<Option<bool>>;  // default: NotImplemented
}
```

`GitHub` answers `reruns_on_ready` from two reads, each made once in a publication however often it polls: the
workflow run the check is a job of, for the file it ran from, and that file at the pushed head,
whose `pull_request` or `pull_request_target` `types` either name `ready_for_review` or do not.
`same_workflow` compares the file each run ran from, the first of the two reads, and is asked of
another run only beside a skip that awaits one; it is `None` where no Actions run is behind one
of them. An `Err` of `reruns_on_ready` is "cannot say", and is waited on. `onevcs-testing`'s host holds no workflow files and
answers the default, so a consumer's skipped check on a draft awaits its run.

Event kinds added: none.

### A hook a publication runs finds its repository from where it starts, never from an inherited `GIT_DIR`

**Recorded from onevcs#188, accepted by the user.** Every publication pushes from a
linked worktree: `local-direct` from a scratch worktree cut for its squash, a change
policy from the session's own worktree, and `integrate` from the publication checkout,
which an operator's checkout may itself be. githooks(5) says git **itself** exports
`GIT_DIR`, `GIT_WORK_TREE` and similar variables to every hook it runs, so that the hook's
own git commands find the repository; in a linked worktree `GIT_DIR` is that worktree's
absolute administrative directory, `.git/worktrees/<name>`. Because git sets them on the
way into the hook, removing them from the command onevcs spawns does not keep them out.
A hook whose tests built a fixture repository and ran git there therefore acted on the
publication instead — the fixture's commit went onto the work being published and its
branch rename renamed the publication's branch — with nothing to say so until history
had changed.

**The environment a hook runs in.** Every hook git runs for a command onevcs makes — the
`pre-push` hook at every publishing push, and the `commit-msg`, `pre-commit` and other
hooks a squash, merge or checkout runs — and the `commit-msg` hook onevcs asks a subject
of itself, starts **without** any variable `git rev-parse --local-env-vars` lists
(`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_PREFIX`, `GIT_CONFIG_PARAMETERS`,
`GIT_CONFIG_COUNT` and the rest). What stays is unchanged: the hook starts at the root
of the working tree being published, so a git command it runs there with no change of
directory reads that repository and sees the commit being pushed; a git command it runs
inside a fixture acts on that fixture; `core.hooksPath` is honoured and carried into a
session's clone as before; arguments, standard input and every other variable —
`ONEVCS_COMPARISON_REMOTE` and `ONEVCS_COMPARISON_BASE` among them — reach the hook as
git hands them over. A hook that read `$GIT_DIR` directly asks
`git rev-parse --git-dir` instead.

**How.** A hook-running command is pointed, for that command alone, at a directory of
shims in the git directory — one per hook git would run, each unsetting those variables
and `exec`ing the real hook — and the directory is removed when the command ends. No
CLI flag, configuration key, type or event changes. A hooks directory git could not read
is left to git as it stands, so whether that is a refusal stays the subject policy's
question.

### An armed merge the host confirms is conflicting ends at once, and a caller may cancel a publication

**Recorded as the manager's ruling for plan `accepted-followups-1002`** (onevcs#278, and the
cancellation contract onepipeline#692 consumes). Both changes are to the same polling loops,
and both end a publication that would otherwise wait out a bound for an answer that is
already known.

**A confirmed conflict ends a `change-auto` watch as `SyncConflict`.** Once its merge is
armed, a `change-auto` publication waits for the host to perform it. When the base moves
under the change so that it conflicts, the host can never perform that merge — and a watch
that read only the checks and the merge waited out the whole checks bound, an hour by
default, reporting `checks-unsettled` for what the host had said at once. So the watch reads
the host's mergeability on every reading, after asking whether the change merged, and a
change request the host confirms conflicts with its base ends the publication as the
existing `PublishOutcome::Failed { kind: FailureKind::SyncConflict, reason, retained }`
(exit `3`), at the first reading that reports it — within one poll interval, never at the
bound. On GitHub that is `mergeable: CONFLICTING` / `mergeStateStatus: DIRTY`. `reason` names
the change request and the mergeability the host reported. The branch stays on its remote,
the change request stays open (its armed merge is not disarmed), and the session record stays
open, for the worker that owns the branch to resolve: a later publication of the session
merges the base, and the change request is adopted again. A mergeability the host has not
computed yet — GitHub's `UNKNOWN` — is **never** read as a conflict and is waited on like any
other "not yet". No failure kind and no event word is added; the engine already reads
`sync-conflict` as a preserving failure, retried onto the same branch with the merge handed
to the worker.

`RemoteHost` gains one defaulted method and the type it answers. The default is the refusal
every additive method has, and a publication reads that refusal as a host that said nothing —
no conflict — so a host written before this method watches exactly as it did:

```rust
pub trait RemoteHost {                                 // beside merged_at:
    fn mergeability(&self, cr: &ChangeRequest) -> Result<Mergeability>;  // default: NotImplemented
}
#[non_exhaustive]
pub enum Mergeability {                                // onevcs::Mergeability, from the crate root
    Mergeable,
    Conflicting { reported: String },                  // the host's own words, quoted by the reason
    Unknown,                                           // not computed yet; never a conflict
}
```

`Mergeability` is `#[non_exhaustive]`, so a later state a host reports is not a breaking
change, and the watch reads every state other than `Conflicting` as no conflict. `GitHub`
answers it from `gh pr view --json mergeable,mergeStateStatus`, and refuses an answer
that carries no `mergeable` or a value that is none of the three, rather than reading it as
either a conflict or a clean merge.

**A caller may cancel a publication.** Exported from the crate root, beside `publish`:

```rust
pub trait PublicationCancellation { fn is_cancelled(&self) -> bool; }
pub fn publish_with_cancellation(
    providers: &Providers<'_>,
    token: &SessionToken,
    request: &PublishRequest,
    cancellation: &dyn PublicationCancellation,
) -> Result<Publication>;

pub trait Vcs {                                        // one defaulted method, beside publish:
    fn publish_with_cancellation(&self, token: &SessionToken, request: &PublishRequest,
        hosting: &dyn Hosting, cancellation: &dyn PublicationCancellation)
        -> Result<Publication>;                        // default: self.publish(..), never cancelled
}

pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented,
                       ChecksFailed, ChecksUnsettled, PushRejected,
                       PushedUnverified, HostPrerequisite, Cancelled }  // 1 | 2 | 3 | 70 | 1 | 1 | 1 | 1 | 1 | 75
// Error gains the matching variant, Cancelled { reason }, beside the others.
```

`publish` keeps its exact signature and is the never-cancelled form; the command line runs it.
Every phase of a publication that waits asks the cancellation at least once a second,
whatever `ONEVCS_CHECKS_POLL_SECONDS` is: the watch of a ready change's checks, a draft's
settle, the settle after an early lift, the watch of an armed `change-auto` merge, and the
wait for the identity's merge queue. A cancelled publication returns `Ok(Publication {
outcome: PublishOutcome::Failed { kind: FailureKind::Cancelled, reason, retained }, .. })`,
and `reason` says what it was waiting on. **Nothing is undone**: the branch stays on its
remote, a change request is neither closed nor deleted (a merge already armed stays armed),
the merge queue ticket is taken back, and the session record stays open — so a later
publication of the session continues the same branch and adopts the same change request.
Publication cancellation interrupts a pending publishing push and reaps its hook descendants.
Preserved branch/session evidence remains available; completed remote updates are reported as
completed, never undone.

`Cancelled` serializes as `cancelled`, and `FailureKind::of(&Error::Cancelled { .. })` is
`Cancelled`. Its exit code is **75** (`EX_TEMPFAIL`: nothing failed, and the same publication
can be asked for again), which no other kind has, so a caller reading `$?` alone cannot take a
cancellation for a verdict. The command line never produces it. Adding the variant is the
breaking part of this change.

`Vcs::publish_with_cancellation` is defaulted to `publish`, so an implementation written
before it compiles and publishes unchanged — and is never cancelled, which is the honest
answer of an implementation that cannot stop: **a backend that does not override it cannot
be cancelled mid-watch**, and a caller handing it a cancellation is answered with whatever
its `publish` returned. `Git` overrides it.

**The testing crate follows.** `onevcs-testing`'s providers take both defaults: their
repository side publishes without waiting, so there is nothing to cancel, and their host never
reports a conflict. Its state document may now name the `cancelled` failure kind inside
`VcsState::publications`.

Event kinds added: none.

### A branch kept as `unknown` names the read that failed

**Recorded as the manager's ruling for plan `accepted-followups-1002`** (onevcs#250). A
classification answers `keep` / `unknown` whenever a read it needed failed — the base,
a place a copy could be in, a live holder's lease, a worktree, a copy's history, or the
host — and that answer is the fail-safe one: nothing is deleted. But it said no more than
that, so every branch kept that way had to be diagnosed by hand before it could be
reclaimed. So a `Retirement` now carries the read that failed. Exported from the crate
root, beside `KeepReason`:

```rust
pub struct UnknownCause { pub operation: String, pub subject: String, pub error: String }

// `Retirement` gains one member and its accessor, and nothing else about it moves:
//   Retirement   pub cause: Option<UnknownCause>   // `null` where a document omits it
impl Retirement { pub fn cause(&self) -> Option<&UnknownCause>; }
```

**The JSON.** Every `Retirement` writes `cause`, as every key of it is written: `null`,
or `{"operation": string, "subject": string, "error": string}`. It is non-null exactly
when `reason` is `unknown`. A document carrying a cause beside any other reason, or one
whose operation, subject or error is blank, does not deserialize; a document without the
key reads as `null`, which is what one written
before this field existed said. So it is in every `retire`, `reclaim` and
`retire-finished` `--json` entry, in the `retirement` of every `recoverable --json` row,
and in the retirement a recorded verdict holds — which is never `unknown`, so its cause
is always `null`.

- `operation` names the read that failed: `census` (the base, where the origin has it,
  or a directory a copy could be in), `copy` (a place's branches, or the origin's),
  `live-holder` (an open session's occupancy lease), `worked-in` (a checkout's
  worktrees, or whether a worktree is dirty), `judge` (a copy's history against the
  base), `supersession` (whether a recorded supersession landed), `open-change` (whether
  the base's history names the change request) or `host-consult` (whether the host
  says the change request merged or is still open).
- `subject` is what it read: a path, the origin's URL, or the change request's URL.
- `error` is the error it got, as the read reported it.

```json
{"class": "keep", "reason": "unknown",
 "cause": {"operation": "copy", "subject": "/home/me/.onevcs/workspaces/project/runs/s-abc/clone",
           "error": "fatal: not a git repository (or any of the parent directories): .git"},
 "identity": "github.com/acme/project", "branch": "feature/done",
 "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c", "base": "main", "proof": null,
 "content_free_commits": [], "superseded_by": null, "differing_paths": [],
 "holders": [{"kind": "checkout", "location": "/home/me/src/project"}]}
```

**The line.** `Retirement::verdict()` — the `keep / reason` every rendering says — reads
`keep / unknown: <operation> failed for <subject>: <error>` for a branch kept as
`unknown`, so a refusal of `retire` or `reclaim`, a `retire-finished` entry and a
`recoverable` row's `Kept:` line each name the read:

```
refused: feature/done of github.com/acme/project is keep / unknown: copy failed for /home/me/.onevcs/workspaces/project/runs/s-abc/clone: fatal: not a git repository (or any of the parent directories): .git, which `onevcs retire` does not delete; nothing was deleted
```

Every other verdict reads as it did. Exit statuses do not move: a refused retirement
still exits `4`.

**What it found on Windows.** The cause named the read that had kept every landed branch
a run clone held as `unknown` there: walking the commits after a recorded landing, `git
rev-list --reverse <landed>..<tip>` in the run clone died with `fatal: failed to stat
'<landed>..<tip>': Filename too long`. Given no `--`, git asks of each revision argument
whether it is also a file by `stat`-ing it under the working tree, and treats any answer
but "no such file" as fatal; under a run clone's path that passes Windows' 260-character
limit, the answer is "too long". So every git read this crate makes that takes a
revision — `log`, `rev-list` and `diff` — ends its revisions with `--`, which tells git
no argument before it is a path and leaves nothing to `stat`. No flag, output or
answer changes anywhere else, and `compat/tests/retired.rs` and `compat/tests/verdicts.rs`
now run on every leg, Windows included.

**The testing crate follows.** `onevcs-testing`'s state document carries `Recoverable`
rows, and a row's `retirement` now writes `cause`, so the document is written at version
17; a version 16 document reads, its retirements reading as ones whose cause is `null`.

Event kinds added: none.

### A verified change request is resumed at its hosted checks, not verified again

**Recorded as the manager's ruling for plan `accepted-followups-1002`** (onevcs#276). A
`change-auto` publication that stops on a red required check has already pushed — and so
verified — its branch and opened its change request, and a host rerun can turn that check
green. Publishing it again used to build a fresh workspace and repeat a verification the
same tree had passed: on one repository, about 20 GB and a live lane run again for a push
that moved nothing. So a publication records the boundary its verification passed at,
and `onevcs publish-branch <branch> --repo <checkout>` — the library's
`publish_branch` — resumes from it. No flag or output changes; the one event kind it adds
is `publication-resumed` (below).

**When it is written.** Once a publication's verification has passed — its publishing
push, and the `pre-push` hook git ran there, accepted — and its change request is open,
opened or adopted. Every change policy writes one; `local-direct` opens no change request
and writes none.

**What it names.** One JSON document, declared in the crate as one type
(`verified::Boundary`):

```json
{"identity": "github.com/acme/project", "branch": "feature/thing",
 "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
 "base": "main", "base_commit": "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c",
 "inputs": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
 "change": "42", "change_url": "https://github.com/acme/project/pull/42"}
```

- `identity` and `branch` — the identity key and the branch published.
- `tip` — the commit verification passed and the push put on the origin, which is the
  change request's head.
- `base` and `base_commit` — the target base: the branch the change request targets, and
  the commit of it verification ran against.
- `inputs` — a SHA-256 over every other input verification read: the `onevcs` version
  that handed it over; the comparison environment the hook was given (`remote` and
  `base`); the provenance trailer keys the branch's preconditions were judged under; and
  the hooks git ran — the `core.hooksPath` the publishing repository was given and, for an
  absolute one, the content of every file directly in it. A relative hooks path is
  resolved in the published tree, so `tip` already names its content.
- `change` and `change_url` — the change request: the host's identifier and its URL.

**What an early lift awaits is on the record too** (onevcs#862). A draft whose workflow
skips its required checks is lifted so that they run, and until they have, the host goes on
counting the draft's skips as passed. So one optional field, written before the draft is
lifted, holds what the lift awaits, and a publication interrupted after that point is
resumed into the same wait:

```json
{"awaiting": [
  {"name": "test", "status": "completed", "conclusion": "skipped", "required": true,
   "head": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
   "url": "https://github.com/acme/project/actions/runs/1/job/1",
   "started_at": "2026-09-30T12:00:00Z", "completed_at": "2026-09-30T12:01:00Z"}]}
```

- `awaiting` — every run the draft reported of each skipped required check the lift awaits a
  run of, as the host reported it: its `started_at` tells a rerun from the draft's own run,
  and its `url` names the workflow a rerun has to come from. Omitted where nothing is
  awaited, and a record without it awaits nothing.
- It belongs to the record's `tip`. Every path that re-enters the change request at that
  head reads it — `publish-branch` resuming, the complete path, and a session
  published again — and a boundary recorded again there carries it over. At another head it
  is ignored.
- A resumed publication that finds the change ready waits for a run of each one's own
  workflow, and ends `checks-unsettled`, merging and arming nothing, where none comes. The
  field is removed once the required checks have settled.
- It is best effort like the record: one that cannot be written is said on stderr, and the
  publication goes on.
- An `onevcs` from before the field finds a record carrying it unreadable, and takes the
  complete path.

**When it is invalidated.** When the change request lands, closes or is retargeted, and
when any component differs: the branch's tip in the checkout it is found in, the inputs
as they would be handed over now, or the change request's head on the host. Any component
the verb cannot read back counts as different, and so does a record that is missing,
unreadable, or not of this shape.

**A base that moved is the host's to judge** (onevcs#371). When the base's tip on the
origin differs from `base_commit` while every other component holds, the boundary still
holds exactly where the host will merge the verified head as it stands, decided by the
rule a publication's sync applies to a moved base (`base_merge`, above): the identity's
`base_merge` is not `always`, the moved base merges into the head without a conflict, and
the host requires no up-to-date branch. The publication then resumes at the hosted checks
— it keeps the head and its checks, pushes nothing, and verifies nothing locally — and
records that decision as its `base-merge` event (`skipped`). Where the host requires an
up-to-date branch, where its answer cannot be read, where the head conflicts with the
moved base, or under `base_merge: always`, the boundary is invalidated: the base is
integrated, a new head is pushed, and it is verified again. A base the origin no longer
has, or whose tip cannot be read, invalidates it too. A boundary that does not
hold is removed — or, where it still awaits runs, left for the new one to replace — and the
publication takes the complete path, exactly as a first publication would, which writes a
new boundary once it has verified again. A change request that lands removes its boundary.

**Resuming.** A boundary that holds is taken up where it stands. The publication opens no
workspace, fetches nothing but a moved base's objects (into the checkout's object store,
moving no ref), and runs no local gate: it holds the branch's publication
lease (naming the checkout the branch was found in), reads the open change request's
hosted checks, and then applies the identity's resolved policy and draft rules as a first
publication does once it has pushed — waits for and judges the required checks, lifts the
draft where the policy lifts it, and enables or performs the merge the policy names
(`change-auto`'s auto-merge among them). It ends in the outcomes and events a first
publication would, without its `fetch` and `push`; a red required check still ends it as a
red check does, and keeps the boundary for the next re-entry. A resumed publication
records its branch identity before anything is recorded against it, because its stream
may hold nothing a first publication's push would have written there (onevcs#318). It
emits `publication-resumed` before its `change-opened`, on every resumed path — whether
or not its base moved — with the payload

```json
{"branch": "feature/x", "head": "<the verified head>", "base": "main", "change_url": "https://github.com/acme/repo/pull/1"}
```

in the `review` phase, at `progress` significance, on the branch-keyed stream the
resuming `publish-branch` writes (`publish-branch-feature-x` for `feature/x`, labelled with the repository's
`identity` as every branch-keyed stream is). It appears on no other stream: a first
publication's `push` already names its branch and head, and it emits none. `status`,
`release status` and `release acknowledge` read its `branch` as they read a push's, so a
resumed change request's URL and its landing commit resolve to that branch's work when the
stream holds no push, as a first publication's do. `change-opened`'s payload is the one a
first publication writes, and a first publication's stream is unchanged. A first publication's `change-opened` is unchanged. A landing it reaches is
recorded on the branch, by ref, in the checkout that keeps it. Stderr says which of the
two it took, and why a boundary did not hold.

Event kinds added: `publication-resumed`.

**Publication holder records are per invocation.** The publication lease is a shared lock,
so it can have several holders at once — two resumes of one branch from one checkout hold
the same one, because both name that checkout. Each holder therefore writes a record of its
own under `$ONEVCS_HOME/publishing/<digest of identity and branch>/`, named
`<lease digest>.<holder id>.json`, where the holder id is unique to the invocation, and
removes only that record when it ends. The record document keeps every field it had. The
inventory (`recoverable`'s `held_by`, and every reader of it) treats every record in that
directory as a holder whose lease it asks, so a branch stays held while any holder is still
running, and one named `<lease digest>.json` — what an earlier onevcs still running on the
host writes — reads as a holder exactly as before.

**Where it is stored, and how that coexists.** `$ONEVCS_HOME/verified/`, one JSON file per
identity and branch, named by a digest of the two — beside the registry and the other host
state, and outside `workspaces/`, so it outlives the publication workspace that verified
the branch and the sweep never reaps it. Each is written whole to a temporary file beside
it and renamed into place; one that cannot be written costs only the resume, said on
stderr. **Nothing else under the state root moves:** the registry, the session records and
the publication leases keep their shapes and versions, and no stream event kind is added,
so the release before this one shares the root without ever reading `verified/` and needs
no migration. `compat/tests/verified.rs` holds the released 0.40.1 to it: over a state
root on which this build left a real boundary, the registry and every session record are
the bytes they were, 0.40.1 answers every read as it does with the record moved aside, and
it publishes the same branch through to the merge without touching the record.

Event kinds added: none.

### A publication whose push landed waits out a host that did not answer, inside its watch's bound

**Approved by the manager's ruling for onevcs#229.** A publication whose push reached
the origin used to end `pushed-unverified` the first time a host read after the push
went unanswered — GitHub's GraphQL allowance spent, or one `5xx` — so finished, verified
work settled failed and its recovery named a verb the branch then refused. Now:

**What is waited on.** Every request a publication makes of its host after its push —
the authenticated user, the change-request lookup, the change request by number, its
check runs and commit statuses, the draft lift and the merge it arms — that the host did
not answer: refused for a rate limit (a `429`, or a `403` GitHub marks as one), failing on
the host's side (`5xx`), or never reached (no HTTP response). Any other answer, a refusal
included, is the answer it always was. A read is sent again whatever stopped it. A write
the host refused for a rate limit did nothing there and is sent again; one that failed or
was never reached may have landed, so opening the change request is sent again only where
the host then lists none for the branch, and the merge only where the host reports the
change unmerged — every other write is not sent again.

**How long.** A rate limit is waited out until the reset the host named — its
`x-ratelimit-reset`, or `Retry-After` from when it answered, and for a GraphQL refusal
that names neither, the `graphql` reset GitHub's `rate_limit` endpoint reports — and
nothing is sent to the host before then. A failing or unreached request, or a rate limit
with no reset to read, is asked again after 1, 2, 4, 8, 16, 32 and then every 60
seconds. All of it is inside the bound the publication's watch already runs under
(`checks.wait_seconds`, `ONEVCS_CHECKS_TIMEOUT_SECONDS`), counted from the push: no new
bound and no new flag. A publication ends `pushed-unverified` only where the next
attempt would fall past that bound, and a caller's cancellation ends a wait as it ends
every other one.

**What it records.** Each wait is one `host-wait` event on the publication's stream, in
the `review` phase at `progress` significance, before the wait begins:

```json
{"call": "GitHub's REST API (GET /repos/{owner}/{repo}/pulls)", "reason": "GitHub's REST API (GET /repos/{owner}/{repo}/pulls) is refused for its rate limit: HTTP 403, limit 5000 (core), 0 remaining, resets at 2026-11-23T12:00:00.000Z", "rate_limited": true, "attempt": 1, "until": "2026-11-23T12:00:01.000Z", "bound": "2026-11-23T12:59:58.000Z"}
```

`call` names the request without the repository, `reason` is what the host's status and
headers said, `rate_limited` whether it was a rate limit, `attempt` counts the waits of
that one request from 1, `until` is when it is asked again and `bound` when waiting stops.

**What it reads over.** The change-request lookup (`GET /repos/{owner}/{repo}/pulls`
with `head=<owner>:<branch>`, `base` and `state=open`), the change request by number
(`GET .../pulls/{number}`), the check runs and commit statuses on its head (`GET
.../commits/{sha}/check-runs`, `GET .../commits/{sha}/status`, with what blocks the merge
read from the base's rulesets and classic protection), and the user lookup (`GET /user`)
are REST requests, which spend the REST allowance rather than the GraphQL one. Arming
auto-merge stays a GraphQL call, which only GraphQL offers.

**The landing command it names.** A `pushed-unverified` reason renders the command that
lands the branch from the branch's own provenance, through the one decision
`onevcs status` (the library's `work_status`) makes for its `next` step: `onevcs publish <token>` where a session
still holds it, `onevcs recover` for an unattested incomplete marker, and
`onevcs publish-branch` only for a branch that verb accepts. Where `onevcs status` would
name no command, the reason says so and why.

The new kind is a variant added to an exhaustive enum of the library surface, which is a
breaking change of that surface, made deliberately by that ruling.

Event kinds added: `host-wait`.

### Every gate run a publication makes is recorded, and every landing says when

Part of upstream per-change telemetry (ai-orchestrator#1508). A change's cycle time is
never one recorded number: a consumer aggregates it from recorded signals — dispatch,
publication attempts, gate runs and their durations, waits, landing — and the gate runs
and the landings are this crate's to record. The kind, its phase rule, its payload and
the two landing fields below are read by `onepipeline`'s change telemetry, built
against this shape; none of them is renamed here alone.

**`gate-run` is emitted once per completed gate run of a publication attempt**, on the
publishing session's own stream. It is measured off the run the publication makes
anyway and never off a second gate or check run:

- **`pre-push`** — the publishing push that executed the repository's own `pre-push`
  hook. The run starts when that push starts and ends when it returns, so whatever git
  and the remote spend around the hook is in it, and `checks` is `[]`. It is recorded
  for every publishing push whose repository has an executable `pre-push` hook (git's
  own hooks directory, `core.hooksPath` honoured): the `local-direct` squash onto the
  base, the merge train's push of its advanced base, and a change-request
  publication's push of its own branch. A push with no hook to run records none. An
  accepted push is `passed` and a refused one `failed`, whoever refused it.
- **`required-checks`** — a change request's required checks. The run starts when the
  publication begins watching the change request's head and ends when the watch
  settles: green (`passed`, or `passed-with-skipped` where a required check concluded
  skipped — the words `checks-settled` already uses), a required check red
  (`failed`), or the bound elapsing — with a check still running or one that ended
  with no verdict — (`no-verdict`). `checks` lists every required check with its own
  times and conclusion exactly as the host reported them, `null` where the host gave
  none. A watch that ends any other way before its checks settle — cancelled, a
  conflict the host confirms, a host that could not be read — completed no gate run
  and records none. Once the checks have settled, the run they completed is recorded,
  and a conflict the host confirms afterwards ends only the wait for the merge.

**Its phase is the gate's, so the producer stamps it**, as it stamps a push's: a local
`pre-push` gate is `integrate` and a change request's required checks are `review`.
`Phase::of(EventKind::GateRun)` answers `None`, and the table above names both rows.

```json
{"gate": "required-checks",
 "attempt": 2,
 "started_at": "2026-10-05T12:00:00.000Z",
 "ended_at": "2026-10-05T12:23:14.200Z",
 "seconds": 1394.2,
 "verdict": "passed",
 "checks": [{"name": "ci / test", "required": true,
             "started_at": "2026-10-05T12:00:41Z", "completed_at": "2026-10-05T12:23:02Z",
             "conclusion": "success"}]}
```

- `gate` — `pre-push` or `required-checks`.
- `attempt` — the 1-based publication attempt within the session, fixed once per
  publication at its first gate run: one more than the highest `attempt` an earlier
  `gate-run` on the same stream carries. A publication's `pre-push` run and its
  required-checks run share one number, a resumed `publish-branch` watch is an attempt
  of its own, and a publication that ended before any gate ran consumes none — what is
  counted is gate runs per change, not invocations *(the manager's ruling on this
  amendment)*.
- `started_at` and `ended_at` — RFC3339, millisecond precision, UTC, the envelope's
  own spelling of a moment.
- `seconds` — `ended_at - started_at`, to the millisecond.
- `verdict` — `passed`, `failed`, `no-verdict`, or `passed-with-skipped`.
- `checks` — for `required-checks`, every required check as
  `{name, required, started_at, completed_at, conclusion}`; the times and the
  conclusion are the host's own words, unparsed. `[]` for `pre-push`.

**Every event that records a landing gains `landed_at` and `landing`**: `merge-completed`,
`change-merged`, and the `change-merged` a late merge is recorded as when a later read
reconciles it. `landing` is the commit the base received the change at (the value
`sha` already carries), and `landed_at` is when the base received it, RFC3339 at
millisecond precision: for a `local-direct` squash, the moment the push that put it
there returned; for a merge the host performed, the time the host reports, whether the
publication's watch saw it or a later read reconciled it. **A late merge records the
host's merge time, never the time it was reconciled**, and a watched one never the time
it was seen. Where the host refuses the read or cannot say, `landed_at` is `null` — the
landing's time is unknown, and no other time stands in for it — while `landing` is
still set.

Two additive, defaulted fields carry what the records need from the host:

```rust
pub struct Check {                       // beside started_at:
    pub completed_at: Option<String>,    // when the host says this run completed
}
pub trait RemoteHost {                   // beside the merge a watch asks about:
    fn merge_time(&self, cr: &ChangeRequest) -> Result<Option<String>> { /* NotImplemented */ }
}
```

`completed_at` is the host's own spelling — GitHub's rollup `completedAt`, an Actions
job's `completed_at` — carried through verbatim and never compared or ordered, omitted
when `None`, and a check an earlier build serialized still reads as one whose completion
that build never recorded *(the manager's ruling on this amendment)*. `merge_time`
answers GitHub's `mergedAt`, `None` while the change has not merged, and is defaulted to
`NotImplemented` like every additive seam method; a caller reads that refusal as a host
that cannot say.

**The envelope keeps its shape and `v: 1`.** A reader that predates the kind skips the
line as one of a kind it has no word for, and a reader that predates the two landing
fields reads the payload it always read. The registry's schema version does not move.

**The testing crate follows.** `onevcs-testing`'s host reports `completed_at` on a check
it was seeded with one, and answers `merge_time` with the moment it recorded a merge
(`HostState::merge_times`, which a journey may seed), so its state document is written
at version 18; a version 17 document reads, its merges reading as ones whose time that
build never recorded.

Event kinds added: `gate-run`.


### Every landing reports the GitHub issues it closes

A consumer relaying landing events — the engine, which moves each closed issue's card to
`Done` — has to know which issues a landing closed, and this crate already knows at the
moment it records the landing: it composed the squash, or it read the merge from the host.
So the landing events say so, and a consumer never reads the host again to find out. This
crate knows nothing about boards or plan stores; the field is the whole interface.

**One field, `closes`, on the events that record a landing:**

- `merge-completed` — a `local-direct` publication's squash, the `merge-completed` that
  follows a watched `change-merged`, and the `integrate` train's.
- `change-merged` — a merge a publication's watch saw, a merge a later read reconciles
  (`status`, `release status` or `publish` meeting a change request a `checks-unsettled`
  close stopped watching), a merge the standings read finds, and a landing `release status`
  finds from the base's history alone.

`closes` is a JSON array of strings, each `owner/name#N` — the repository's owner and name
as GitHub spells them, and the issue's number — distinct ignoring case, in the order each
first appears, and `[]` when the landing closes none. Every one of those events this
release emits carries it. **A reader of an event an older release wrote, which has no
`closes`, reads it as `[]`.** Every other field of those payloads, every event kind, the
envelope (still `v: 1`), `PublishOutcome`, `Publication` and every other public Rust type
are unchanged, and every emitter builds the field through one function.

One function is added, so a consumer reads the field the way this crate writes it rather
than by its own reading of the payload. It changes no existing type:

```rust
pub fn landing_closes(envelope: &Envelope) -> Result<Vec<String>>;
// an event without `closes` — an older release's landing, or any other kind — reads as `[]`;
// a `closes` that is not a list of `owner/name#N` is `Error::Invalid`, never a partial set
```

**Where each landing's set comes from:**

- **A `local-direct` squash**: the issue-closing references the squash message already
  carries forward (`Closes #7`, `fixes: owner/other#3`, `Resolves <issue URL>`), each
  resolved — `owner/name#N` as written; a `github.com` issue URL as `owner/name#N`; a bare
  `#N` against the identity's own GitHub repository. A reference that names no GitHub
  issue — an issue URL on another host, or a bare `#N` on an identity with no GitHub
  repository — is left out of `closes` and is still carried in the squash message.
- **The `integrate` train**: it carries its candidates' closing lines into each squash
  commit it lands exactly as a `local-direct` publication does, and reports them the same
  way, so what it reports is what its commit carries.
- **A change request**: GitHub's own `closingIssuesReferences` of that change request —
  each node's repository owner, name and number — read in the request that already records
  its merge: `gh pr view --json state,mergeCommit,closingIssuesReferences` for a watched
  merge, the same read with `headRefOid` for a late one, and
  `closingIssuesReferences(first: 100) { nodes { number repository { name owner { login } } } }`
  in each alias of the standings query. **Recording closures sends no request the merge
  read did not already send.** A `gh` that does not know the field, or a credential
  GitHub will not show the closing issues to, refuses the whole read naming it; that read
  alone is asked again without the field, because whether the change merged is the
  answer. Such a landing — and one whose answer names a node no issue can be read out of,
  which is refused whole rather than read in part — is still recorded, reports `[]`, and
  says so on stderr in a warning that carries the host's own refusal. Such a `[]` means
  the closures could not be read, not that none closed. A consumer treats it as closing
  nothing: the card of an issue it did close then waits for the on-demand reconcile. The
  one added request is sent only on such a refusal *(the manager's ruling on this
  amendment)*. A host implementation other
  than this crate's `GitHub` reports none, so its landings carry `[]`.
- **A landing found from the base's history alone** — `release status` reading the change
  request's number in the base with no read of that change request from the host in the
  same process: the issue-closing lines of the landing commit's own message, parsed as a
  `local-direct` squash's are, with a bare `#N` resolved against the identity's own
  repository. Where the same process did read the change request from the host, that read's
  `closingIssuesReferences` is what is reported — `[]` where that read could not hear
  them, with nothing else standing in for the host's answer. **A `[]` on such an event is not evidence
  that the landing closed nothing**: GitHub can close an issue from a change request's
  description, which its merge commit need not carry *(the manager's ruling on this
  amendment)*.

**Readable after the fact.** Every `change-merged` a late-merge reconcile or the standings
read records is appended to the stream of the session that opened the change request
whenever one exists, so a consumer re-reading that session's persisted stream
(`EventStream::open`) after the session closed finds the landing with its `closes`.

A `local-direct` publication of `github.com/owner/name` whose commits carry `Closes #7`,
`fixes: owner/other#3`, `Resolves https://github.com/owner/name/issues/9`, a second
`Fixes #7`, `closes Owner/Name#9` (the URL's issue in another case), and
`Closes https://git.example.com/owner/name/issues/4` records:

```json
{"kind": "merge-completed",
 "payload": {"identity": "/srv/repos/name/.git",
             "sha": "1c5a0b1e8e3f3c2d6b9a4f0e7d8c9b0a1f2e3d4c",
             "base": "main",
             "landed_at": "2026-10-18T12:00:00.000Z",
             "landing": "1c5a0b1e8e3f3c2d6b9a4f0e7d8c9b0a1f2e3d4c",
             "closes": ["owner/name#7", "owner/other#3", "owner/name#9"]}}
```

— and its squash still carries each distinct closing line between the subject and the
trailers: `Closes #7`, `Fixes owner/other#3`, `Resolves owner/name#9` and
`Closes https://git.example.com/owner/name/issues/4`.

Event kinds added: none.


### A stack base merges several unlanded parents onto a root, and is pushed with no change request

**Recorded as the plan's agreement** (plan `authoring:pr-feedback-rework`, node
`onevcs-stack`, which owns this contract; `op-stack`, `op-rework` and `op-readjust`
restate it). A team reviews a large project as a stack of small drafts only if a change
building on two earlier drafts can be drafted against both of them: drafted against the
root it lacks their work, and drafted against one of them it shows the other's diff as its
own. Until this amendment `onevcs` stacked a session on one parent only. A **stack base**
is the branch such a change is drafted against — cut from a root, carrying a merge of
several parent branches in a declared order — and owning it here keeps every push a
remote sees inside the one library that already guarantees base history is never
rewritten.

```rust
pub struct StackBaseRequest {
    /// The identity (normalized origin) or a registered checkout path.
    pub repo: String,
    /// The full branch name, e.g. "<host prefix>stack-base/<plan>/<node>".
    pub branch: String,
    /// The root base the branch is cut from, e.g. "main".
    pub root: String,
    /// The parent branches, merged in this order; at least two.
    pub parents: Vec<String>,
    /// Session labels, as `session open --label` takes them.
    pub labels: BTreeMap<String, String>,
}
pub struct StackParent { pub branch: String, pub head: Sha }
pub struct StackBase {
    pub branch: String,
    pub head: Sha,
    pub parents: Vec<StackParent>,
    pub outcome: StackBaseOutcome,
}
#[non_exhaustive]
pub enum StackBaseOutcome {
    Created,
    Advanced,
    Unchanged,
    Conflicted { session: SessionToken, conflict: OpenConflict },
}
pub fn assemble_stack_base(providers: &Providers, request: &StackBaseRequest) -> Result<StackBase>;
```

All five are re-exported from the crate root. `StackParent::head` is the commit the
origin had that parent at when the call read it; `StackBase::head` is where the branch
stands — what was pushed, what the origin already had, or, for `Conflicted`, the commit
the merge left in progress is being made on. The `--json` form serializes the outcome
with a `kind` of `created`, `advanced`, `unchanged` or `conflicted`, the last carrying
`session` and `conflict` beside it.

```
onevcs stack-base REPO --branch B --root R --parent P1 --parent P2 [--parent P]... [--label KEY=VALUE]... [--json]
```

**What it does.**

- **An absent branch** — nothing on the origin and nothing on this host carries the name
  — is cut from `origin/<root>`, each `origin/<parent>` is merged into it in order, a
  merge commit per parent and never a fast-forward, and it is pushed as a new ref:
  `Created`.
- **An existing branch**, on the origin or held on this host, first has `origin/<root>`
  merged where it does not already contain the root's head — so work that landed on the
  root since, a parent's squash among it, reaches the base before any parent — and then
  each named parent's current head it does not already contain, in order. That is
  `Advanced` with a forward-only push, or `Unchanged`, with nothing merged or pushed,
  when the root's head and every named parent are already contained and the origin
  already has the branch. Never a rebase and never a force-push, so the base's history
  is never rewritten and every change drafted against it can merge it forward.
- **The parent list may shrink between calls.** A parent named by an earlier call and
  not by this one — because it landed — is never merged again and never unmerged: its
  earlier merge stays in the history, and its work is now also carried by the root. A
  newly named parent is merged like any other. `parents` still names at least two
  branches; a request naming fewer is refused (exit `2`) with nothing opened or pushed.
  A consumer left with one unlanded parent bases on that parent's branch and stops using
  the stack base, and one left with none bases on the root. A request naming its own
  branch as root or parent, the root as a parent, a parent twice, or a name the origin
  does not carry is refused the same way.
- **A merge conflict** is left in progress in a session opened on the branch, exactly as
  `session open` without `--refuse-conflicts` leaves a continuation's: `MERGE_HEAD`, the
  unmerged entries and git's markers, and the same `OpenConflict` — whose `base_commit`
  is the head being merged and whose `branch_tip` is where the branch stood before it.
  The answer is `Conflicted { session, conflict }`, exit `3`, with the session token
  printed on stdout in both forms; nothing is pushed. A later call with the same request
  resumes that same session, and once its merge is concluded and committed merges the
  parents still to merge and pushes: `Advanced`. A merge still unconcluded is
  `Conflicted` again; one whose conflicts are all staged and uncommitted is refused as a
  sync conflict naming the commit that concludes it, and the session is left holding it.
- Every other call closes the session it worked in before answering, the branch handed
  back to the execution checkout as every close hands one back. A call that fails once
  it has begun merging — a boundary refusal, a push the origin declines — first puts the
  branch back at the commit it found it at, so a merge that never reached the origin is
  never the copy the next call continues; a branch that copy leaves at a root it has not
  moved past is still absent, and the next successful call is `Created`.

**What it does not do.** No change request is opened, and the push does not run the
repository's merge path — it is pushed as `preserve` pushes, without the `pre-push` hook
and never forced, because a stack base only merges branches each verified on its own
change request. It does pass the public boundary first, against `origin/<root>`, like
every other write to a remote: a refusal pushes nothing and fails the call naming it. It
works from the origin alone: on a host whose state root has never seen the branch, the
origin's copy is continued.

**A stack base is a name, never a shape of history.** Every merge
commit it writes, the root's included, carries the trailer
`<prefix>Stack-Base: <parent>@<sha>` under the rules file's `trailer_prefix` — the merged
branch and the commit it was merged at — and its parents are read back off the merges of
its own first-parent line. What makes a branch a stack base is its name alone: a
`stack-base` path segment followed by at least two more, the plan and the node —
`<host prefix>stack-base/<plan>/<node>` — and the verb refuses (exit `2`) a `--branch`
outside that namespace with nothing opened or pushed, so every branch it writes is one.
Never its commit content, its ancestry, a head it shares with a stack base, or this
host's record of an assembly, so every host — one that never saw it assembled included —
classifies one ref one way. Every other branch is ordinary, and its base is the one the
session that cut it recorded — the root only where no session recorded one — which
`recoverable` and `onevcs status` both judge it against: a change a session cut on a
stack base with commits of its own is listed by `recoverable` against that stack base
with its landing guidance — and `publish-branch`, given no `Change-Base` trailer, lands a
branch onto that same recorded base, so the offered command opens the child's change
request against the stack base with the child's own diff — and one at the stack base's very head holds nothing beyond its
base and is reported, and offered a next step, exactly as any such branch is — not
listed, and `nothing-to-publish` in `status`. So
`recoverable`, in both its default and `--all` forms, does not list a stack base as
preserved work, and the retirement pass offers it no landing verb and never classifies it
`superseded-with-changes` — it is kept as `unmerged-unique-commits` while it holds what
its root does not. `onevcs status` names it: the `--json` report's `version` moves to `12`
with `branch.stack_base`, `{parents: [{branch, head}]}` — each parent a `Stack-Base`
merge of the branch's first-parent line brought in, at the newest head merged, a dropped
parent included — and its `next` names no landing verb, because a stack base is drafted
against and never landed.

Event kinds added: `stack-base-assembled`.

- `stack-base-assembled` — `{branch, root, parents: [{branch, head}], head, outcome}`,
  where `outcome` is `created`, `advanced`, `unchanged` or `conflicted`. At `integrate`:
  several branches brought together onto a root, proposing nothing. Exactly one per call
  that returns a `StackBase`, on the stream of the session the assembly was made in; a
  call that fails returns its error and emits none. Deliberately not `push`, for the
  reason `branch-preserved` is not.

**The testing crate follows by needing nothing.** `assemble_stack_base` asks
`providers.hosting` for the public boundary's visibility read and nothing else, and the
repository side is git's own, as `preserve`'s is: it asks `providers.vcs` nothing, and the
session it may leave is one of this host's state root. So a consumer drives it over a real
on-disk origin with `onevcs-testing`'s hosts — which leave that read at the seam's
default, recorded as unknown and therefore screened like any other unanswered
destination — and the testing crate's existing surface does not move.

## Recovery detail and branch tips

`Vcs::recoverable_matching(&self, scope: Scope, selection: &Selection) ->
Result<Vec<Recoverable>>` and `preserved_matching` keep their signatures and
selection semantics. Recovery retains the same withheld-row rule, landing and
retirement vocabulary, label matching and unknown-session refusal.

```rust
pub enum Detail { Full, Decision } // Default: Full; serde: kebab-case
// Selection gains pub detail: Detail, #[serde(default)].
// Selection gains pub branch: Option<String>, #[serde(default, skip_serializing_if = "Option::is_none")].
// Recoverable gains pub tip: Option<String>, #[serde(default)].
```

`tip` is the full object name of the commit the branch stands at in the row's
`checkout`. It is written on every row, including `null` only when that branch's
ref cannot be read there. Older stored rows without it deserialize as `None`.
`onevcs recoverable --json` and `--all --json` both carry it.

`Selection::default()` remains the whole report at `Full`. The CLI accepts
`onevcs recoverable --detail <full|decision>`, defaulting to `full`. `Full` is the
complete existing row. `Decision` returns exactly the same rows, with identical
`identity`, `branch.branch`, `branch.base`, `checkout`, `tip`, `landed` state and
evidence, presence and value of `held_by`, `retirement`, `session`, `labels` and
`recover_command`. Only in `Decision`, `stopped_because` may be empty,
`branch.change_url` and `branch.change_base` may be null, and `net_negative` and
`on_origin` may be absent where computing them costs Git work.

No registry, session, stream or other existing `$ONEVCS_HOME` file migrates.
Disposable recovery proof caches may live only under `cache/recoverable/v1/`.
What is kept there, and what removes it, is *What the recovery cache keeps*, below.
Deleting, corrupting or making that cache unreadable changes no answer. Entries
are derived only from immutable inputs, with complete Git-context guards; mutable
holders, leases, publication, landing and supersession records remain fresh.
Raw Git output over full immutable object ids may be shared across identities and
branches: its key binds the repository path and context fingerprint, complete
argument vector and every object id, cache format version, Git executable, and
config, attributes, layout and object-availability guards. Such entries store no
semantic landing or retirement verdict and no mutable state.
The object guard verifies each directly named tip/base/object argument by its
content hash on every hit, plus object-store layout, availability and access
metadata. A store's loose objects and packs may only grow: an entry records the
generation of every store it was read from, and a hit requires each loose object
and pack that generation listed to be present still with the same file identity,
so a fetch that adds objects keeps reuse while a prune, repack, removal or
in-place rewrite recomputes. Everything else in a store — its directory and
`info/` (alternates, commit graphs) — must be unchanged, and replace refs,
grafts, a shallow boundary and alternates invalidate exactly as before. Growth
is safe because an answer over full object ids cannot change when objects are
only added. An answer that depended on an absence is never stored, so a grown
store never reuses one: no error or refusal (any stderr, any read failure, any
status the query's kind does not admit) is written, and nothing is written
unless every named object is present and hashes to its name at that moment.
It neither walks reachability nor hashes entire packs. Corruption
deeper in history that those directly named objects do not expose is outside
that guard; an uncached Git read only detects it when it reads the affected
object. Unsupported configurations or layouts delegate to Git.

Sweep keeps a closed session's record and labels while its branch holds unlanded
work, even when preserve pushed its tip to origin and its disposable checkout is
gone, including when only the preserved origin copy remains. Sweep judges the
recorded preserved tip through that same proof; missing local refs are not a
landing and do not expand recovery's rows. The semantic landing/retirement proof
recovery uses is the authority:
no, unknown, in-part, superseded-with-changes and unreadable evidence retain.
Deletion requires confident proof no work remains — `retirable`, or `keep` with
reason `is-base` (every copy at or behind the base) — plus existing age, owner,
occupancy and dirtiness protections. Pool-slot ownership rules remain intact.
Previously lost records are not reconstructed.
An existing selected checkout that Git cannot read refuses the recovery query,
naming that checkout and Git's diagnostic; a missing disposable checkout remains
absent. This deliberately corrects v0.42.0's successful empty answer for an
unreadable selected clone containing private work. Recovery's result has no
separate findings channel in which to carry that unanswered read alongside rows.

The testing-provider state document advances to version 19 for `Recoverable.tip`;
older provider documents remain readable with a defaulted tip. This changes no
file shape in the real Git provider’s `$ONEVCS_HOME`.

### What the recovery cache keeps, and what removes the rest

`cache/recoverable/v1/git/` holds one stored answer a file, and `stores/` what each object
store held. Both keep their format, names, keys and validity rules, so an `onevcs` released
before this goes on sharing them. Two things remove what is no longer in use, and neither
changes an answer: a record or a file that cannot be read or written, or a race that is lost,
costs a later read time and fails no read and no close.

**A read records which answers it used.** While a public read works out one thing, every file of
`git/` it reuses or stores is noted, and when that work ends without an error one *uses record*
is written by atomic rename, at `uses/<name>.json`:

```json recovery-uses-record
{"version": 1, "reader": "recovery", "checkout": "/home/me/src/project",
 "about": "4f2c1d0e9b8a7f6e5d4c3b2a190817263544f5e6",
 "against": "90ab12cd34ef56ab78cd90ef12ab34cd56ef78ab",
 "entries": ["00048ac0046dae20d70f7d1deec1cd97fc1442c6e558f2f5d7403d35b4c2bc3d.json"]}
```

| Field | Type | Holds |
|---|---|---|
| `version` | integer, `1` | The shape of this record |
| `reader` | string | One word for the public read the work was done for: `recovery`, `landing`, `session`, `holders` or `sweep` |
| `checkout` | string | Absolute path of the checkout the work was asked in |
| `about` | string | The branch tip's full commit id. For the check of what a base gained, the base's full ref name |
| `against` | string | The full commit id of the base it was compared with |
| `entries` | array of strings | File names in `git/`, sorted |

`<name>` is the SHA-256, in hex, of `reader`, `checkout` and `about` joined by NUL. Where the
record already there has the same `against`, the new entries join its own. Where it has another,
it is replaced, and every file only it named is deleted. A record that would not change is not
rewritten. Every entry a read leaves stored is named by a record.

A branch that landed, or that holds nothing beyond its base, is finished, whether or not it is
deleted: the read that finds so deletes the entries this work used and those an earlier record
of it names, sparing one that other work of the same read used for an unfinished branch, and
leaves no record. A branch landed only in part, or one nothing could decide about, is not
finished. An entry another record still names may be deleted; that reader works it out again.

**A close cleans up.** `Git::close_session`, and so `onevcs session close`, ends with a pass over
`git/`, `stores/` and `uses/`, when one is due: 1 hour after the last, or at the next close while
the last left files unexamined. One pass runs at a time, and a close that finds another running
makes none. A pass opens or deletes at most 20,000 files of the cache, and ends after 1 second of
its own work, its listings and its reading of refs included, whichever comes first; on a disk
however slow it deals with at least one file or removes one, so a backlog always drains. It
removes:

- each uses record, with the entries it names, whose checkout is gone, or whose `about` is neither
  the commit of any ref in that checkout nor, for a ref name, a ref there. This covers a branch
  that moved, and one deleted before any read found it finished;
- each file whose format is not the running build's, and each staged `.tmp` file, once it was last
  written over 1 day ago. The day is what lets two versions share one state root;
- each file last used over 14 days ago.

A file's modification time is its last use: a read that reuses a file more than 1 day after it
sets it to now, and otherwise leaves it alone. The pass reads refs, starts no git process and
deletes nothing else, and a checkout it cannot read, as opposed to one that is gone, keeps its
records. Where it ended is `cleanup.json`:

```json recovery-cleanup
{"version": 1, "finished_at": "2026-12-20T09:00:00Z", "more": true,
 "after": "git/00048ac0046dae20d70f7d1deec1cd97fc1442c6e558f2f5d7403d35b4c2bc3d.json"}
```

| Field | Type | Holds |
|---|---|---|
| `version` | integer, `1` | The shape of this file |
| `finished_at` | string | When the last pass ended, RFC 3339 |
| `more` | boolean | Whether that pass left files unexamined |
| `after` | string | Present only while `more` is true: the last file examined, as `<directory>/<file name>` |

A pass examines `uses/`, `git/` and `stores/` in that order, each by file name, and one that
follows an unfinished pass begins at the first place after `after`, whether or not that file is
still there. It begins at the beginning where `after` is missing or unreadable.

The pass runs at a session's close and nowhere else, and no recovery read makes one. So on a host
that never closes a session, nothing removes old formats, files unused for 14 days, or the answers
of deleted and moved branches.

**Diagnostics.** Where `ONEVCS_CLEANUP_DIAGNOSTICS` names a file, each pass appends one JSON line:
its `pid`, `finished_at` and `took_ms`, how many files it `listed`, `examined` (opened or deleted)
and `removed`, and `more`. It names no file, repository or branch, and a line that cannot be
written changes nothing.

Public items, commands, flags and event kinds added: none.


### Private work informs public repositories, and public output never names it

The user's ruling, taken as one general feature: private repositories may inform public
ones through generic examples, while nothing published to a public destination reveals a
private repository's names, paths, identifiers or contents. Every write this crate makes
to a public destination is held to one check before its first remote mutation, and two
new commands make the same check, and an identity's visibility, available to any
policy consumer. The authoritative definitions are in `crates/onevcs/src/boundary.rs`,
`export.rs` and `rules_apply.rs`; this amendment is held to them by `tests/contract.rs`.

**Visibility.** A repository is `public`, `private` or `unknown`, and only `public` is
public: `effective(unknown)` and `effective(local-only)` are `private`. A registry
identity records what it last learned, in three optional keys each omitted while it says
nothing — `visibility` (default `unknown`), `observation` (`host`, `override` or
`unknown`; where the recorded visibility came from) and `observed_at` (RFC3339, UTC,
millisecond precision) — so **the registry is written at version 7**; a version 6
document is one that has recorded nothing, is read as version 7 and written back at 7,
and every build since version 6 reads a later version as its own shape and keeps the keys
it does not know. `tests/golden/registry-v7.json` is the checked-in document. A rule may
declare `visibility: public|private` — **the rules file is at version 4**, and the key is
refused by name at an earlier declared version — which overrides the host outright: the
host is not asked and the identity records `observation: override`. Otherwise GitHub is
asked (`gh api repos/{owner}/{name}`: `public`, and `private` or `internal` as private)
when a checkout is registered, by a read that no kept answer serves (below), and **at every
write that could reach a public destination**; its answer is recorded as `observation: host`, and a
probe the host refuses (a `404`, a `401`, a `403` that is not a rate limit) is recorded
as `unknown` — never as the last answer — so a refusal is private wherever terms are
derived. A REST probe the host **did not answer** — a rate limit (a `403` with no
requests remaining, a `Retry-After`, or a message saying so; any `429`), a `5xx`, or no
HTTP response at all — is asked once more of GitHub's GraphQL API
(`repository(owner, name) { visibility }`), which draws on an allowance of its own:
`PUBLIC` is public, `PRIVATE` and `INTERNAL` are private, an answer carrying no
visibility is refused as the REST read refuses one, and an answer is recorded exactly
as a REST answer is (`observation: host`, stamped now). A REST refusal is the host's
answer and is never asked again of GraphQL. Only where GraphQL does not answer either
does the probe say nothing about the repository: it records nothing, so a visibility
recorded before it stays in the registry, and the write that asked is held as an
unavailable check with the reason `host-visibility` before any term is derived, while
`boundary inspect` answers `unknown`. **A recorded observation never stands in for an
unanswered probe**, at a write or at a read that asked. The held write's reason names the REST API that did not answer and why, with
the limit and reset the response's headers supplied as numbers, and never the
repository; it is retried by publishing again once the host answers, and needs no flag
or declaration. A local-only identity is never
probed. **A write is let through unchecked only where its destination is verified not
public**: a rule declaring it private, a host answering private, or a local-only
identity no rule calls public. A hosted destination whose visibility the host refused to
say is screened as a public one would be, so an unverified destination never receives an
unchecked write. That screen derives terms exactly as `boundary check` does over the
write's scope: the destination itself, where the scope selects it and it is not public,
contributes its terms like any other private repository.

```yaml
version: 4
rules:
  - match: {host: github.com, owner: hiddenco}
    visibility: private
  - match: {host: github.com, owner: sample-owner, name: openwidget}
    visibility: public
default: {publication: change-open, approvals: required}
```

**Terms.** A check derives terms from the private identities its scope selects, each read
out of the commit its registered checkout's `HEAD` names — never a worktree, so a dirty,
untracked or ignored file says nothing — with no network request:

1. `owner/name` matches case-insensitively, anywhere, which covers its URL forms (`https`,
   `git@host:owner/name(.git)`, and the normalized remote `host/owner/name`);
2. the bare repository name and the package names its committed manifests declare match
   as **whole words only**, so `quietharbor` never matches inside `quietharborage`;
3. a bare or package term equal to the name of a repository the registry knows is
   public, the login of an owner that owns a public repository, or a word in the shipped
   generic-word list is **narrowed to owner-name-only**: it matches only the fully
   qualified `owner/name` standing on its own (`.git` after it included);
4. an owner that owns no public repository yields a whole-word owner term; an owner that
   owns one yields none. The generic-word list narrows bare and package terms only, so an
   owner of only private repositories whose login is a common word is still a term.

The manifests read are Cargo's `[package].name` and every `[workspace].members` entry's
own `Cargo.toml` (`exclude` honoured), `package.json`'s `name` and every `workspaces`
entry's own `package.json` (an array, or an object's `packages`; a scoped `@scope/name`
also yields `name`), and `pyproject.toml`'s `[project].name` and `[tool.poetry].name`. A
member pattern may use `*` within a path segment. A manifest that does not parse, and a
member named literally whose manifest is not committed, make the check unavailable. A
member that is a git submodule, literal or matched by a glob, is read from the commit its
gitlink records, out of the submodule's repository in the registered checkout and never
fetched; where that commit is not available locally the check is unavailable.

The generic-word list is data: `crates/onevcs/src/boundary/generic-words.txt`, headed
`# onevcs generic words, version 2`, several thousand common English and software words
and the conventional names of test, tooling and workspace-support packages (`e2e`,
`test-utils`, `i18n`), one entry per line, sorted and unique. An entry is lowercase ASCII
letters and digits, optionally joined by single interior hyphens —
`[a-z0-9]+(-[a-z0-9]+)*` — and narrows only a term equal to it as a whole once
normalized and folded: a compound is never generic because each of its segments is, so
`e2e-harness` is a term while `e2e` and `harness` are not. Changing it changes which names
narrow, and moves its version; version 2 admitted digits and hyphens in an entry.

A repository may commit `private-terms.toml` at its root — or the same declaration as
YAML, `private-terms.yaml` or `private-terms.yml`; two of them at once are refused as
ambiguous:

```toml
schema_version = 1
terms = ["Lantern", "harborlight"]

[[exceptions]]
term = "Lantern"
action = "case-sensitive"

[[exceptions]]
term = "quietharbor-core"
action = "owner-name-only"
```

The declaration's data model — `schema_version` 1 or 2, `terms`, `exceptions`, and from
version 2 `replacements` and `phrases` — and what makes one invalid are the
[private-terms specification](https://github.com/nickderobertis/privateterms/blob/main/spec/private-terms.md)'s
(Specification 1, *The declaration*); its file names and both encodings are the
`privateterms` crate's bindings, and onevcs reads it with `privateterms::parse`, from the
committed tree. `terms` are added as whole words. Each exception names a derived or
declared term, compared without case, and only narrows: `drop` removes the rule,
`whole-word` and `case-sensitive` (which keeps the exception's own spelling) narrow it, and
`owner-name-only` replaces it with the fully qualified `owner/name` — applying them is
onevcs's, as deriving the terms is. A declaration the model refuses (an unsupported
version, a version-1 file carrying `replacements` or `phrases`, an unknown key, an empty
term, one term in two exceptions), one naming a term the repository neither derives nor
declares, or one naming the repository's own `owner/name` (which always matches) is
refused — and a refused or unreadable declaration makes the check unavailable with the
reason `declarations` rather than passing. A missing declaration uses the automatic terms.

**One matcher** owns every comparison, and it is the `privateterms` crate's: what
normalization, a word boundary, each `TermMode` and the phrase exemption mean is
Specification 1's *Matching*, and onevcs holds no matcher of its own. The publication
check, `boundary check`, `boundary sanitize`, export and the exposure audit all match
through it.

**Host public phrases** (amended). A host may list exact phrases it declares public even
though a private repository's term occurs inside them, in `$ONEVCS_HOME/public-phrases.yml`
— under the same onevcs home as `rules.yml`, `releases.yml` and `branches.yml`. No onevcs
command writes it; it is host state a person edits:

```yaml
version: 1
phrases:
  - "box-ab"
```

`version` is required and only `1` is read; `phrases` is a required list of strings. An
unknown key, a phrase empty once normalized, YAML that does not parse, a file that cannot
be read, and a path that is not a regular file are **refused**; phrases that are one once
normalized and folded are kept once, the first as written. A **missing** file means no
phrases, and every check behaves exactly as it did before the file existed. The file is
read only by a check that has at least one term rule to match — an empty term scope reads
nothing, the phrase file included — and a refused or unreadable file makes that check
**unavailable** with the reason `public-phrases`: `boundary check` exits 2 with
`{"verdict":"unavailable","reason":"public-phrases"}`, and a publication says `the public
boundary check is unavailable: public-phrases` and makes no remote mutation. Its private
evidence's `detail` says what was wrong with the file, never a phrase's text.

The exemption is the one matcher's, so every check honours it alike: a hit lying wholly
inside a standing occurrence of a phrase is not a hit, exactly as Specification 1's
*Matching* states the phrase rule (with the phrase `box-ab` and a whole-word term `ab`,
`ran on box-ab` carries no hit and `box-ab-2` and `box-ab and ab` still do). The file's
phrases are unioned with every level's `phrases` (below); it is deprecated in favour of
them, and read exactly as before. The private-term derivation, the generic-word list, term
scopes, the rules file and the registry are unchanged by it.

On the library surface, `public_phrases()` answers `PublicPhrases::default()` for a
missing file and `Error::Invalid` — naming the file and the problem, never a phrase — for
a refused or unreadable one; `PublicPhrases::phrases` is the phrases as written, in file
order, deduplicated. `TermMatcher::with_phrases` compiles a matcher with them,
`TermMatcher::new` keeps meaning no phrases, and `TermMatcher::exempted` counts the term
hits in a text a phrase exempted. `check_public_output`,
`check_public_output_with_evidence`, `repository_boundary` and every command's flags keep
their signatures. A consumer keying a cache of boundary passes reads `public_phrases()`.

**Private-term levels, replacement, `boundary sanitize` and `boundary terms`** (amended).
Beside **reject**, the boundary has a **replace** action: a term declared with a
replacement is rewritten to its neutral word in prose a public write carries, safely and
automatically, from one declaration a repository or a host owns. The model, the layered
precedence, matching and replacement are Specification 1's (*Layered declarations and
precedence*, *Replacement*, *Locators*), implemented by the `privateterms` crate; what is
onevcs's is deriving terms, finding the levels, scopes and every publication check.

*Finding the levels.* A check's levels, nearest first, are found once for **each registered
checkout** of each identity its scope selects — never a session's transient worktree: the
repository's committed declaration (`HEAD` of its registered checkout, any of the three file
names); each ancestor directory of the checkout holding a declaration file, up to and
including the home directory (for a checkout outside it, up to but excluding the
filesystem root), read with `privateterms::read_dir_level`; and the fallback,
`$ONEVCS_HOME`, which also reaches a check whose scope selects no checkout. A directory
level's and the fallback's `terms`, the terms its `replacements` name, and its `phrases`
join every check whose scope selects a repository beneath it (the fallback's: every check
whose scope is not the explicitly empty list). Each checkout's chain is resolved with
`privateterms::resolve` — the caller's entries first, a later one winning, then the nearest
level naming the term, then reject — and the chains are merged rule by rule: where two
checkouts resolve one term differently, the term is rejected. Each level file is read once
per call. A missing file anywhere is nothing, so a host with no level file behaves exactly
as before. A refused or unreadable directory or fallback level makes the check unavailable
with the reason `term-levels`. `public-phrases.yml` is read exactly as before and its
phrases unioned with the levels'. Every check keeps its meaning: `boundary check`, every
publication, export and the exposure audit reject every rule's hit, a replaceable one
included.

```toml
# ~/work/private-terms.toml, above every checkout under ~/work
schema_version = 2
phrases = ["harborlight-bridge"]

[[replacements]]
term = "harborlight"
with = "a private service"

[[replacements]]
term = "lantern"
reject = true
```

*`boundary sanitize`* (`onevcs boundary sanitize --input -`, and
`sanitize_public_output(input: SanitizeInput) -> Result<SanitizeAnswer>` with
`sanitize_public_output_with_evidence(input, &mut Vec<Evidence>)`) reads:

```json
{"destination": "public",
 "text": ["..."], "paths": ["..."], "metadata": ["..."],
 "fixed": {"text": [], "paths": [], "metadata": []},
 "scope": ["github.com/acme/quietharbor"],
 "replacements": [{"term": "harborlight", "with": "a private service"}, {"term": "lantern", "reject": true}],
 "locators": [{"kind": "item", "value": "plans:x"}]}
```

`text`, `paths` and `metadata` are rewritable entries (default `[]`); `fixed` (optional,
each list default `[]`) holds entries that are checked and never rewritten; `scope` is
exactly `BoundaryInput`'s; `replacements` (optional, default `[]`) is the caller layer,
`privateterms::Replacement` entries, a later one winning, over every level; `locators`
(optional, default `[]`) are the identifiers the caller's diagnostics would print, each a
`kind` — `source`, `item`, `field`, `metadata-key`, `comment`, `path` or `identity` — and a
`value`. It answers on standard output and exits **0** pass, **1** refuse, **2**
unavailable:

```json
{"verdict": "pass", "text": ["..."], "paths": ["..."], "metadata": ["..."], "replaced": 2, "unfixed": []}
```

```json
{"verdict": "refuse", "surface": "text", "text": ["..."], "paths": [], "metadata": [], "replaced": 0,
 "unfixed": [{"surface": "text", "index": 0, "fixed": false}]}
```

```json
{"verdict": "unavailable", "reason": "replacements"}
```

`text`/`paths`/`metadata` are the rewritable entries after replacement, same length and
order, on pass and refuse; `replaced` counts the spans rewritten; `unfixed` lists, on
refuse, every entry (rewritable or `fixed`, by its own list's index; `surface` one of
`text`, `path`, `metadata`, `locators`) still carrying a term after replacement, and the
refusal's `surface` is the first of them. `locators`, on pass and refuse, is the same
length and order as the input's — each the crate's `Locator` serialised, a string or
`{"redacted": true, "kind": "...", "ordinal": n}` with ordinals from 1 in order — and is
omitted when the input gave none. A destination that is not public passes with its entries
unchanged, `replaced: 0`, and no term derived. The order is fixed: read every level once;
resolve the scope's derived rules, the level terms and the caller's entries with
`privateterms::resolve`; compile one `privateterms::Matcher` with every phrase; answer the
whole call unavailable (`replacements`) if `check_replacements` fails; `replace` each
rewritable entry, which re-matches what it produced; then `find` over every fixed entry and
screen every locator with `Matcher::screen_locators`, refusing on any hit. A redacted
locator makes the verdict `refuse` and is listed in `unfixed` as
`{"surface": "locators", "index": i, "fixed": true}`. An `unavailable` answer carries no
locators, and its caller redacts every locator with `privateterms::redact_all`. A refusal
says where, never what, exactly as `boundary check` does; nothing but the answer is written
to standard output, and no evidence file is written by either command.

*`boundary terms`* (`onevcs boundary terms --input -`, and
`declared_terms(request: TermsRequest) -> Result<TermsAnswer>`) reads
`{"scope": [...], "replacements": [...]}`, both optional and meaning what they mean to
`boundary sanitize`, and answers at exit 0
`{"terms": [{"term": "...", "mode": "whole-word", "case_sensitive": false, "action": "replace", "with": "..."}]}`
— one entry per rule after resolution, `action` `replace` or `reject`, `with` only for
`replace` — or, at exit 2, `{"verdict": "unavailable", "reason": ...}` when it cannot
decide (a replacement carrying a term included). It is the one command that emits terms,
and it writes them to standard output only — never to stderr, a log, the evidence store or
any cache. **Its answer is private output: a caller holds it in memory and must never write
it anywhere.**

*Locators in every diagnostic.* Specification 1's locator rule binds `boundary sanitize`
and `boundary check` and every refusal and unavailability they report, on standard output,
standard error and the evidence store. What onevcs would itself print — a declaration or
level file's path, a repository identity, a refused entry's path — is screened with the
call's matcher, and once a check is unavailable every one is redacted (`kind` `path` or
`identity`), keeping the level's kind and the problem's kind in plain words: a refused
level file inside a checkout whose directory is named after a private repository is
reported as `the directory level's declaration at <redacted path 1> is refused
(malformed): ...`, and a refused `paths` entry as `a refused path entry: <redacted path
1>`. Every verdict and exit code is unchanged, and a diagnostic's text changes only where it
would otherwise have printed a term.

*Sanitised prose writes.* On an identity that publishes through a change request, a change
request's **body** — when it is opened, and when `change describe` replaces it — and every
**review reply** pass through sanitisation, with the scope's terms, the levels of the
repository being published and no caller layer, before the boundary check they already
pass; what is written to the host (and recorded) is the body as published, and a squash
body composed from a change request's body uses that. **Titles stay reject-only
everywhere**, because a title becomes the landed subject. Commit messages, added lines,
paths, branch names and every field of a `local-direct` publication stay reject-only:
nothing a commit carries is rewritten.

**Budget.** One sanitise call stays as fast as the one check call it stands in for — one
matcher pass, no network call, no process beyond the one a screened write's policy call
already is — registered as `public-boundary-sanitize-latency` in `crates/onevcs/budgets.yaml`.
Where `ONEVCS_BOUNDARY_DIAGNOSTICS` names a file, a sanitisation's line (`check:
sanitize`) also carries `levels`, `replacement_us`, `matcher_builds`, `replacement_passes`
and `rematches`.

**Term scope.** By the user's ruling, which private identities a check derives terms from
is caller-supplied scope, and no check lists an account's repositories. `registry` (the
default) derives from every registered identity whose effective visibility is private —
private, unknown and local-only alike. `identities` derives only from the named identities
whose effective visibility is private: a named public identity adds none, and a named
identity that is unregistered, or whose committed declarations cannot be read, makes the
check unavailable. An empty `identities` derives nothing and reads no registry entry,
manifest or declaration. Per-repository declarations and exceptions apply within the
scope. There is no rules-file setting for term sources. Every publication entry point and
export takes a scope: the library through its request's `term_scope`, the command line
through a repeatable `--term-scope <identity>` or `--term-scope-empty`, which are mutually
exclusive.

`onevcs publish` takes a term scope as `--term-scope` (repeatable) or `--term-scope-empty`, beside the options the earlier amendments gave it.

**The publication check (amended)** runs on `publish`, `publish-branch`, `recover`, `preserve`,
`integrate --push` (direct integration), `change describe` (title and body, which is how
a drafter's final output is rechecked) and a resumed verified publication, after
everything the publication will write is known and before any remote mutation — the push,
the change request's opening, a description's write. One remediation policy, identical for
every publication; no branch, node, label or flag exempts anything:

- **(a)** every added line, every new path, every outgoing commit's message, the branch
  name, and the change request's title and body are checked in full;
- **(b)** a removal never refuses: a removed line, a deleted path, and the removal side
  of any outgoing commit's diff against any of its parents — a merge's against either
  parent included — pass whatever they carry, wherever the removed text was.
- **(c)** text a branch adds and later removes — by a later commit or in a merge — was
  never public at the base, so the commit that added it is refused for the addition;
  no removal is read to decide it.
- **(d)** a term-bearing line moved or copied elsewhere, or reintroduced by a later commit,
  is an addition and refuses. Rename detection is not asked: a renamed file is a deleted
  path and an added one, so renaming away a term-bearing path passes while its new path
  and its lines are checked where they land.

Each outgoing commit — everything the published revision reaches that the destination
base does not — is diffed against **every one of its parents**, and every one of those
diffs is held to (a): no line is excused because another parent carries it, so
content a merge writes — its resolution, or what it brings in from either side — is
checked as the merge's own. **Commit author and committer
identities are not read**, by the user's ruling. **A binary file's contents are not
term-checked** — its path is — so a binary blob carrying a private term is outside what
this check can see.

The check walks every commit the published revision reaches that the destination base
does not, so every parent of an outgoing commit is either outgoing or reached by the
base. Text any diff removes was therefore written either by an outgoing commit, whose
addition (a) checks, or by a commit of the destination's own history, which the check
already treats as public for additions alike. A change request's rendered diff shows
removed lines against the merge base of the branch and its destination, which that
base reaches. Exempting removals therefore exposes nothing the check does not already
treat as public.

No check produces `Surface::Removal` any longer. The variant and its wire word `removal`
are kept so that a reader of `boundary schema` version 3 reads unchanged;
`BOUNDARY_SCHEMA_VERSION` stays 3. `change describe`, `boundary check`, export and the
exposure audit have no removal rule and are unchanged.

**A refusal** is `Error::GateFailed` (exit 1, `FailureKind::Gate`) and **an unavailable
check** is `Error::Invalid` (exit 2); neither adds a failure kind. Both say only *where*
the check stopped — `public output carries a term of a private repository in <surface>`,
or `the public boundary check is unavailable: <reason>` — and never the term, the
identity or the path. For `host-visibility` the reason goes on to say what did not
answer and why — `the host did not answer whether the destination is public — GitHub's
REST API (GET /repos/{owner}/{repo}) is refused for its rate limit: HTTP 403, limit 5000
(core), 0 remaining, resets at <RFC3339>; retry once the host answers` — and its
`Evidence::Unavailable` carries, as an unavailable check redacts every locator, the
destination as `identity` `<redacted identity 1>` and, as `detail`, that same account
with the limit and reset followed by `gh wrote: <redacted detail>` — what `gh` wrote can
quote the repository, and nothing screened it. What the check found is written, as JSON,
to a file under `$ONEVCS_HOME/boundary/evidence/` in a mode-0700 directory with mode
0600, which the refusal names; that is the caller-owned private sink on the command line,
and the library hands the same detail to `check_public_output_with_evidence`'s caller.
The file's path is a locator like any other: a refusal prints it screened by the call's
matcher (verbatim where it carries no term), and an unavailable check prints it redacted,
as `<redacted path 1>`.

**Diagnostics.** Where `ONEVCS_BOUNDARY_DIAGNOSTICS` names a file, each check appends one
JSON line: `check` (`publication`, `fields` or `export`), `verdict`, `total_us`,
`derivation_us`, `diff_us`, `matcher_build_us`, `matching_us`, `terms`, `identities`,
`commits`, `paths` and `bytes`. It carries no term, identity, path or text; it is how the
release-binary tier times the check from inside the binary. `bytes` counts the added
text the check matched. A file that cannot be written is a warning on standard error
naming the problem and the file's path as a locator — screened by the call's matcher
where the check refused or passed, and redacted as `<redacted path 1>` where it was
unavailable; the verdict and exit code are unchanged.

**Export** copies one directory of a private branch into a public repository as one new
neutral commit. The source branch's complete net diff to the commit it left its identity's
base at — deletions and renames included — must be inside `--directory`, or it is
refused. Both directories must be relative and normalized (no root, `.`, `..`, empty
segment, `.git` or backslash). Every regular file (`100644` or `100755`) crosses
with its mode once screened; symbolic links and submodules remain refused with
`it carries a symbolic link` and `it carries a submodule`. Only committed blobs
are read. Before anything is written, the directory's paths and contents, each path as it
is written under `--target-directory`, the source branch's own commit messages since its
base, its name, both directories, the new branch name and the commit message the export
generates itself are matched against every private identity's terms in the export's scope —
the registry by default. The destination must be verified public. One commit is written
on the destination's fetched base (`origin/<default>`) with the directory re-rooted under
`--target-directory`, under the subject `Add generic example fixtures`, authored and
committed by `Example Export <export@example.invalid>`, and `--branch-name` is cut there
locally. The result is `{"branch", "head"}` and refers only to the public result. No
private history, note, trailer, hash, filename, name, source ref or attribution enters the
public tree, commit, ref or output; nothing is pushed — an export is never a publication or
a landing — and a refusal leaves no branch. Every refusal says which step stopped and
nothing it read.


Export screening follows these rules:

1. Every file's path and contents use the existing term matcher. Valid UTF-8 with
   no NUL is screened whole as text. Every maximal run of at least four printable
   characters in raw bytes is also screened as UTF-8, UTF-16LE and UTF-16BE.
   Gzip (initial magic `1f 8b`, including concatenated members) and ZIP (initial local
   header, read through the central directory, stored and deflate methods, including
   zip64) are decoded recursively; each layer is screened the same way and every ZIP
   member name is screened as a path. No other format is opened.
2. Fully readable means valid UTF-8 with no NUL, or gzip or ZIP whose every layer
   and member decodes and is fully readable. Anything else crosses only when its
   path relative to `directory` matches `accepted_opaque`; otherwise the refusal is
   `it carries a file whose contents cannot be checked`. Accepted content is still
   screened as far as it reads. A found private term always refuses, taking precedence
   over unreadability, with the file named privately.
3. Named constants cap nesting depth, decoded bytes per file, decoded bytes across
   the export, and the read buffer. Both byte caps exceed the realistic budget set.
   Decoding streams and stops as soon as a bound would be passed; the count exceeds
   a cap by at most one buffer. Passing any bound refuses as cannot be checked,
   regardless of accepted patterns.
4. Private evidence locates findings at the file path, then one segment per layer
   (`!gzip`, `!zip:<member path>`), then `@<byte offset>` in the innermost layer,
   followed by `:utf16le` or `:utf16be` for a UTF-16 run. Member-name findings end at
   their segment, for example `cases/a/model.3mf!zip:3D/3dmodel.model@1042`.
   An outer path or complete member path carrying a private term keeps the existing
   screened path rendering; layer markers, offsets and encoding suffixes remain literal.
5. A spec v1 source LFS pointer is replaced by its object from the checkout's local
   LFS store, fetching only missing objects using the host's `git lfs` from source
   `origin`'s endpoint and retaining fetched objects for retries. SHA-256 and size
   must match; missing or disagreeing objects refuse with
   `an LFS object it points to cannot be read`. Resolved bytes receive normal screening.
6. Destination tracking resolves `filter=lfs` against the resulting tree using Git
   attribute precedence, combining base `.gitattributes` and carried plain attribute
   files. Tracked blobs hold spec v1 pointers byte-identical to `git lfs` output;
   objects are stored locally and uploaded with `git lfs` to destination `origin`.
   Untracked paths hold raw bytes. All screening precedes destination writes; objects
   are stored and uploaded next, and only successful uploads permit the commit and
   branch. Missing git-lfs or upload failure refuses with
   `its destination's Git LFS store could not take its objects`, creating no commit
   or branch. No ref is pushed; an uploaded object may remain unreferenced.
7. `validate_accepted_opaque` runs before any read. It refuses an empty or rooted
   pattern, `.`, `..`, empty or `.git` segment, backslash, failed compilation or
   duplicate with `an accepted opaque pattern it carries is malformed`. Matching is
   case-sensitive against file paths relative to `directory`: `*` and `?` stay within
   one segment, `**` is a whole segment matching any number, and `[...]` is a class.
   Patterns never name ZIP members. Each accepted file and its matching pattern is
   recorded privately; patterns matching nothing or only fully readable files are
   recorded unused. `accepted_opaque` defaults to an empty vector when omitted from
   serialized requests and is omitted when empty. No destination content carries a
   pattern. The CLI has no pattern flag.
8. Screening cannot see text in pixels or geometry, compressed text in unopened
   formats (PNG `zTXt`, PDF streams, `.bgcode` blocks, `.7z`), encodings beyond UTF-8
   and UTF-16, terms shorter than four consecutive printable characters, or obfuscation
   such as base64. Unopened binary formats therefore require acceptance.
9. The export diagnostics retain all existing fields and add `extraction_us`,
   `decoded_bytes` (all files as decoded when stopped), `opaque_files`, `lfs_objects`,
   `lfs_bytes` and `lfs_us`, including on refusal. Refusals say
   `the export is refused: <step>. ...`, with findings kept private.
10. An exported LFS branch publishes every pointer and object to destination origin,
    both with `publish-branch` and when published from a session opened on that branch
    as an export consumer opens it.


**The testing crate follows.** `onevcs-testing::export_fixtures` builds the shared
export carriers in code, with no committed binaries. `sample_set` contains
`notes.md`, `frame.jpg`, `frame.png`, binary `model.stl`, XML-only `model.3mf`, and
`print.gcode.gz`; a plant's term sits in exactly its carrier. Text without a term
is the clean counterpart. A planted term must fit its selected carrier: JPEG APP1
payloads are limited to 65,533 bytes, leaving 65,494 term bytes for `JpegExif` and
65,456 for `JpegXmp`; the 80-byte STL header leaves 64 term bytes for `StlHeader`.
An oversized plant is a caller programming error: `sample_set` deliberately asserts
with the carrier, term-byte limit and actual term length, never truncating, dropping
or splitting the term. `sample_opaque_patterns` returns `*.jpg`, `*.png`, `*.stl`.
`lfs_attributes` tracks `*.jpg`, `*.png`, `*.stl`, `*.3mf`, `*.gz`, each with
`filter=lfs diff=lfs merge=lfs -text`. `layered` encodes text (UTF-8 input has no NUL)
then wraps innermost first; `ZipName` uses the text as its member name.
`zip_with_unreadable_member` has one clean XML member and a member named `visible`
with the supplied text and unreadable kind. `gzip_of_zeros` repeats a precomputed
member so many GiB remain cheap to build.

```rust
pub mod export_fixtures {
    pub enum Carrier { JpegExif, JpegXmp, PngText, StlHeader, ThreeMfMember, ThreeMfMemberName, GzipPayload, MarkdownText }
    pub struct Plant { pub term: String, pub carrier: Carrier }
    pub fn sample_set(plant: Option<&Plant>) -> Vec<(String, Vec<u8>)>;
    pub fn sample_opaque_patterns() -> Vec<String>;
    pub fn lfs_attributes() -> String;
    pub enum Encoding { Utf8, Utf16Le, Utf16Be }
    pub enum ZipForm { Stored, Deflate, Zip64 }
    pub enum Layer { Gzip, Zip { member: String, form: ZipForm }, ZipName { form: ZipForm } }
    pub fn layered(text: &str, encoding: Encoding, layers: &[Layer]) -> Vec<u8>;
    pub fn gzip_members(texts: &[&str]) -> Vec<u8>;
    pub enum UnreadableMember { Encrypted, Lzma }
    pub fn zip_with_unreadable_member(kind: UnreadableMember, visible: &str) -> Vec<u8>;
    pub fn gzip_of_zeros(decoded_len: u64) -> Vec<u8>;
}
```

**`rules apply`** composes a base rules file with overlays, in order, and installs the
result atomically at the registry's rules reference — or at `$ONEVCS_HOME/rules.yml`,
recorded as the reference, where the registry names none. An overlay is a rules file
whose every key is optional. A later overlay's rule with the same `match` as an earlier
rule is laid over it in its place, field by field; a rule matching anything else goes in
front, so it takes precedence under first-match-wins; a later `default:` replaces the
composed default field by field; the composed version is the highest declared. Every file
is strict here — an unknown key is refused by name — and the base, every overlay and the
composition are validated before anything is written, so invalid input, `--dry-run`, and
an interruption before the replacement leave the installed rules unchanged. No host path
is compiled in.

**`boundary inspect`** reads `{"repository": "..."}` and answers `{"visibility": ...}` —
and nothing else: no term, no echo of the identity, no provenance.

**A read of a visibility may be a day old, in both directions.** `boundary inspect`,
`inspect_repository` and `inspect_repositories` answer from the registry's record while it
is GitHub's answer (`observation: host`) less than 24 hours old, for every command and
every program on the host, and otherwise ask GitHub and record what it says with when. So
until the day ends or somebody refreshes, **a repository made private may still be treated
as public, and one made public as private** — and what a caller then writes to the latter
is not screened for private names. An unknown, a refusal, a request GitHub did not answer
and a value a rule once set are never reused: each is followed by a new question. A rule's
`visibility:` still wins over anything kept, and is still recorded as an override.
`boundary inspect --refresh`, and `refresh` on `InspectManyRequest`, ask GitHub whatever is
kept and change what every later command answers; one GitHub does not answer says `unknown`
and leaves the kept answer standing. **No write this crate makes is screened by a kept
answer**: a publication, an export, a preservation and a description ask GitHub each time,
as stated above, and the two writes that read the recorded answer instead (a publication
that defers its checks, and a review reply) are as they were.

**`inspect_repositories`** answers several repositories in the order asked, for at most one
question to the host: one GraphQL query carries the visibility of each that has no kept
answer and, where `required_checks` is set, what a merge into each one's default branch
requires — the active rules GitHub applies to that branch and the one classic protection
rule, as `required_checks_on` reads them. What a merge requires is never kept. Classic
protection GitHub does not show this credential is `unconsulted`, never "nothing required":
GitHub answers a credential that does not administer the repository a null rule and no
error. `kept` is true exactly where the visibility is the host's kept answer and no question
was asked about it; it is `false` where no kept answer was used — the host was asked, a rule
declares it, or there is no host to ask. A repository that cannot be resolved, or that
GitHub did not answer for, is `Unknown` and `Unreadable` in its own entry and fails no
other. `Hosting::ask_together` is the question; it is defaulted to `NotImplemented`, and a
host that does not answer it is asked about each repository in turn, which a line on stderr
says. **An implementation that wraps another `Hosting` must forward it**, or its callers lose
the single question.

**`boundary check`** reads a `BoundaryInput` (its `destination` may be omitted and taken
from `--destination`, and must agree where both are given), prints its verdict, says the
neutral reason on stderr, and exits 0 to pass, 1 to refuse and 2 when unavailable.
**`boundary schema --json`** prints the versioned JSON schemas of every boundary command,
generated from the Rust definitions, with `schema_version` 4;
`tests/golden/boundary-schema-v4.json` is the checked-in copy (and
`tests/golden/boundary-schema-v3.json` the version before it). Version 2 added the
`host-visibility` reason to the unavailable verdict's `Unavailability`, version 3 the
`public-phrases` reason, and version 4 adds the `sanitize` half (`input`, `output`) and
the `terms` half beside the unchanged `inspect` and `check` halves, and the `term-levels`
and `replacements` reasons to `Unavailability`; a reader pinned to an earlier version reads
a new reason as no verdict, which stays closed, and must re-pin to read it.

```
onevcs boundary inspect --input - [--json] [--refresh]
onevcs boundary check --destination <visibility> --input -
onevcs boundary sanitize --input -
onevcs boundary terms --input -
onevcs boundary schema --json
onevcs export --from <identity> --branch <ref> --directory <relative-dir> --to <identity> --target-directory <relative-dir> --branch-name <neutral-local-ref> [--json] [--term-scope <identity>]... [--term-scope-empty]
onevcs rules apply --base <file> [--overlay <file>]... [--dry-run]
onevcs publish <token> [--term-scope <identity>]... [--term-scope-empty]
onevcs publish-branch <branch> --repo <path> [--term-scope <identity>]... [--term-scope-empty]
onevcs recover <branch> --repo <path> [--term-scope <identity>]... [--term-scope-empty]
onevcs preserve <branch> --repo <repo> [--term-scope <identity>]... [--term-scope-empty]
onevcs integrate <branch>... [--push] [--term-scope <identity>]... [--term-scope-empty]
onevcs change describe <token> [--term-scope <identity>]... [--term-scope-empty]
```

```json
{"destination": "public",
 "text": ["a generic example"], "paths": ["examples/demo.txt"],
 "metadata": ["chore: add an example"],
 "scope": ["github.com/hiddenco/quietharbor"]}
```

```json
{"verdict": "refuse", "surface": "text"}
```

```rust
pub enum Visibility { Public, Private, Unknown }            // serde: lowercase; Default: Unknown
impl Visibility { pub fn effective(self) -> Visibility; pub fn is_unknown(&self) -> bool; }
pub enum Observation { Host, Override, Unknown }             // serde: lowercase; Default: Unknown
// registry::Identity gains: pub visibility: Visibility, pub observation: Observation,
//                           pub observed_at: Option<String>; and Identity::new(origin, gate)
// rules::Rule gains: pub visibility: Option<DeclaredVisibility>
pub enum DeclaredVisibility { Public, Private }             // rules::; serde: lowercase
pub enum TermMode { Substring, WholeWord, OwnerNameOnly }   // privateterms::TermMode, re-exported; serde: kebab-case
pub struct TermRule { pub term: String, pub mode: TermMode, pub case_sensitive: bool }   // privateterms::TermRule, re-exported
pub enum TermScope { Registry, Identities(Vec<String>) }    // Default: Registry; wire: absent | [identity]
pub struct BoundaryInput { pub destination: Visibility, pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String>, pub scope: TermScope }
pub enum Surface { Text, Path, Metadata, Content, Removal, CommitMessage, Branch, Title, Body }
pub enum Unavailability { Registry, Rules, Unregistered, Declarations, Matcher, History, HostVisibility, PublicPhrases, TermLevels, Replacements }   // serde: kebab-case
pub enum BoundaryVerdict { Pass, Refuse { surface: Surface }, Unavailable { reason: Unavailability } }   // tag: verdict
pub enum Evidence { Term { surface: Surface, at: String, rule: TermRule, identity: String }, Unavailable { reason: Unavailability, identity: Option<String>, detail: String } }
pub struct RepositoryBoundary { pub visibility: Visibility, pub terms: Vec<TermRule> }
pub type PrivateTerms = privateterms::Declaration;   // { pub schema_version: u32, pub terms: Vec<String>, pub exceptions: Vec<TermException>, pub replacements: Vec<Replacement>, pub phrases: Vec<String> }
pub use privateterms::Exception as TermException;   // { pub term: String, pub action: ExceptionAction }
pub enum ExceptionAction { Drop, WholeWord, CaseSensitive, OwnerNameOnly }   // privateterms::ExceptionAction, re-exported
pub use privateterms::{Replacement, Locator, LocatorKind};   // Replacement::{Replace { term, with }, Reject { term }}
pub struct TermSource { pub identity: String, pub owner: Option<String>, pub name: String, pub packages: BTreeSet<String>, pub declaration: Option<PrivateTerms> }
impl TermSource { pub fn from_committed(checkout: &Path, identity: &str) -> Result<TermSource>; }
pub struct PublicNames { pub repositories: BTreeSet<String>, pub owners: BTreeSet<String> }
pub struct TermMatcher;
impl TermMatcher { pub fn new(rules: Vec<TermRule>) -> Result<TermMatcher>; pub fn rules(&self) -> &[TermRule]; pub fn find(&self, text: &str) -> Vec<usize>; }
impl TermMatcher { pub fn with_phrases(rules: Vec<TermRule>, phrases: &PublicPhrases) -> Result<TermMatcher>; pub fn exempted(&self, text: &str) -> usize; }
pub struct PublicPhrases { pub phrases: Vec<String> }       // Default; serde
pub const PUBLIC_PHRASES_FILE: &str = "public-phrases.yml";
pub const PUBLIC_PHRASES_VERSION: u32 = 1;
pub fn public_phrases() -> Result<PublicPhrases>;
pub struct InspectRequest { pub repository: String }
pub struct InspectAnswer { pub visibility: Visibility }
pub const PRIVATE_TERMS_FILE: &str = "private-terms.toml";
pub const PRIVATE_TERMS_VERSION: u32 = 2;
pub const BOUNDARY_SCHEMA_VERSION: u32 = 4;
pub fn derive_terms(sources: &[TermSource], public: &PublicNames) -> Result<Vec<TermRule>>;
pub fn boundary_schema() -> serde_json::Value;
pub fn repository_boundary(repository: &str) -> Result<RepositoryBoundary>;
pub fn inspect_repository(request: &InspectRequest) -> Result<InspectAnswer>;
pub struct InspectManyRequest { pub repositories: Vec<String>, pub required_checks: bool, pub refresh: bool }   // Default
pub struct RepositoryInspection { pub repository: String, pub visibility: Visibility, pub kept: bool, pub required_checks: Option<RequiredChecksAnswer> }
pub fn inspect_repositories(providers: &Providers<'_>, request: &InspectManyRequest) -> Result<Vec<RepositoryInspection>>;
pub trait Hosting { fn ask_together(&self, visibility_of: &[RepositorySlug], required_checks_of: &[RepositorySlug]) -> Result<(Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>)> { /* NotImplemented */ } }
pub fn check_public_output(input: BoundaryInput) -> Result<BoundaryVerdict>;
pub fn check_public_output_with_evidence(input: BoundaryInput, evidence: &mut Vec<Evidence>) -> Result<BoundaryVerdict>;
pub struct FixedEntries { pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String> }   // Default
pub struct LocatorInput { pub kind: LocatorKind, pub value: String }
pub struct SanitizeInput { pub destination: Visibility, pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String>, pub fixed: FixedEntries, pub scope: TermScope, pub replacements: Vec<Replacement>, pub locators: Vec<LocatorInput> }
pub enum SanitizeSurface { Text, Path, Metadata, Locators }   // serde: kebab-case
pub enum EntrySurface { Text, Path, Metadata }   // serde: kebab-case
pub enum Unfixed { Rewritable { surface: EntrySurface, index: usize }, Fixed { surface: EntrySurface, index: usize }, Locator { index: usize } }   // wire: {"surface", "index", "fixed"}
impl Unfixed { pub fn surface(&self) -> SanitizeSurface; }
pub enum SanitizeAnswer { Pass { text: Vec<String>, paths: Vec<String>, metadata: Vec<String>, replaced: u32, unfixed: Vec<Unfixed>, locators: Vec<Locator> }, Refuse { surface: SanitizeSurface, text: Vec<String>, paths: Vec<String>, metadata: Vec<String>, replaced: u32, unfixed: Vec<Unfixed>, locators: Vec<Locator> }, Unavailable { reason: Unavailability } }   // tag: verdict; locators omitted when empty
pub fn sanitize_public_output(input: SanitizeInput) -> Result<SanitizeAnswer>;
pub fn sanitize_public_output_with_evidence(input: SanitizeInput, evidence: &mut Vec<Evidence>) -> Result<SanitizeAnswer>;
pub struct TermsRequest { pub scope: TermScope, pub replacements: Vec<Replacement> }   // Default
pub enum TermAction { Replace { with: String }, Reject }   // tag: action; serde: kebab-case
pub struct DeclaredTerm { pub term: String, pub mode: TermMode, pub case_sensitive: bool, pub action: TermAction }   // action flattened: "action": "replace", "with": "..."
pub enum TermsAnswer { Terms { terms: Vec<DeclaredTerm> }, Unavailable(TermsUnavailable) }   // untagged
pub enum TermsUnavailable { Unavailable { reason: Unavailability } }   // tag: verdict
pub fn declared_terms(request: TermsRequest) -> Result<TermsAnswer>;
pub trait RemoteHost { fn visibility(&self) -> Result<Visibility> { /* NotImplemented */ } }
// PublishRequest, BranchPublishRequest, RecoverRequest, PreserveRequest, IntegrateRequest
// and ChangeDescription each gain: pub term_scope: TermScope  (omitted on the wire when Registry)
pub struct ExportRequest { pub from: String, pub branch: String, pub directory: String, pub to: String, pub target_directory: String, pub branch_name: String, pub term_scope: TermScope, pub accepted_opaque: Vec<String> }
pub struct Exported { pub branch: String, pub head: String }
pub const EXPORT_SUBJECT: &str = "Add generic example fixtures";
pub const EXPORT_AUTHOR_NAME: &str = "Example Export";
pub const EXPORT_AUTHOR_EMAIL: &str = "export@example.invalid";
pub fn export(providers: &Providers<'_>, request: &ExportRequest) -> Result<Exported>;
pub fn validate_accepted_opaque(patterns: &[String]) -> Result<(), Error>;
pub struct RulesApplyRequest { pub base: PathBuf, pub overlays: Vec<PathBuf>, pub dry_run: bool }
pub struct RulesApplied { pub path: PathBuf, pub installed: bool, pub rules: RulesFile, pub document: String }
pub fn rules_apply(request: &RulesApplyRequest) -> Result<RulesApplied>;
```

`TermSource`, `PublicNames`, `derive_terms` and `TermMatcher` are the derivation and
the matcher the check itself runs, public so that a reader of a repository the registry
does not hold — the exposure audit below — derives and matches through the same code
rather than a copy of it.

**The exposure audit** is `crates/onevcs-exposure-audit`, an unpublished workspace crate:
a read-only command that surveys what public repositories and boards already carry of a
set of private identities, matching through `TermMatcher` and deriving through
`derive_terms` with no term-matching code of its own, and writing its findings only into a
mode-0700 directory outside every checkout. Nothing it commits names a real private
repository. It builds its matcher with `TermMatcher::with_phrases` over `public_phrases()`;
a refused or unreadable phrase file stops the run before any surface is scanned, in its
`exposure-audit:` / `ACTION:` form, naming the file and nothing private. An exempted
occurrence is not a finding: the coverage manifest gains exactly one line,
`Occurrences exempted by host public phrases: <n>`, and the vault's full-findings report a
section, `## Exempted by host public phrases`, listing where each exempted occurrence is.
No public output carries a phrase.

**Residual limits, stated plainly.** Paraphrase and abbreviation are invisible to any term
list. A scoped check is blind to every private identity outside its scope, so a worker that
learned a private name from a repository its plan does not name is not checked for it. An
unscoped check knows no private repository that is not registered on this host until a
declaration names it. Binary contents are not term-checked. Commit identities are not read.

Event kinds added: none.


### A change request's review feedback is read, and answered where it was left

Reviewers leave their feedback on the change request, where they review the code, so a
run reads it from there and answers it there. Both are typed operations over the host,
re-exported from the crate root, and the change request on the host is the record of
review state: a consumer derives from the host alone what it has answered and how.

```rust
/// A change request, named by the session that published it or by its URL.
pub enum ChangeRef { Session(SessionToken), Url(String) }     // serde: kebab-case
/// The host's own stable id for a comment (GitHub's node id).
pub struct CommentId(pub String);                               // serde: transparent
#[non_exhaustive]
pub enum CommentKind {                                          // serde: tag "type", kebab-case
    /// A comment in a review thread on the diff.
    ReviewThread { thread: String, path: String, line: Option<u32>, outdated: bool, resolved: bool },
    /// A review's summary body; `state` is the host's word (commented, changes_requested, approved).
    Review { state: String },
    /// A top-level conversation comment.
    Conversation,
}
pub struct ReviewComment {
    pub id: CommentId,
    pub kind: CommentKind,
    pub author: String,
    pub body: String,
    pub url: String,
    pub created_at: String,   // RFC 3339
    pub updated_at: String,   // RFC 3339; differs from created_at once edited
    pub in_reply_to: Option<CommentId>,
    /// True for a reply onevcs itself posted (it carries the reply marker).
    pub ours: bool,
    /// The reply marker parsed, exactly when `ours`.
    pub reply_marker: Option<ReplyMarker>,
}
pub struct ReplyMarker { pub in_reply_to: CommentId, pub key: String, pub label: Option<String> }
/// Opaque to callers; carries what the transport needs to read only what changed.
pub struct ReadMarker(pub String);                              // serde: transparent
/// What the host charged for one read, from the responses' own allowance figures.
pub struct ReadCost { pub graphql_points: u32, pub rest_requests: u32 }
pub struct ReviewRead {
    pub change_url: String,
    /// Every comment created or edited after `since` (all of them when `since` is None),
    /// and every comment whose thread's resolved or outdated flag changed since `since`.
    pub comments: Vec<ReviewComment>,
    pub marker: ReadMarker,
    /// True when nothing new was read since `since`.
    pub unchanged: bool,
    pub cost: ReadCost,
}
pub fn review_comments(providers: &Providers, change: &ChangeRef, since: Option<&ReadMarker>) -> Result<ReviewRead>;

/// `key` is the caller's idempotency key: calls on one host post at most one reply carrying it.
/// `label` is written into the marker (`label=<label>`); `verified_absent` skips the read of
/// the thread before posting, for a caller that has just read it and found no reply with `key`.
pub struct ReplyRequest {
    pub change: ChangeRef, pub comment: CommentId, pub body: String, pub key: String,
    pub label: Option<String>, pub verified_absent: bool,
    pub term_scope: TermScope,   // #[serde(default)], omitted when Registry
}
/// `existing` is true when a reply carrying the key was already on the host and nothing was posted.
pub struct PostedReply { pub id: CommentId, pub url: String, pub threaded: bool, pub existing: bool }
pub fn reply_to_comment(providers: &Providers, request: &ReplyRequest) -> Result<PostedReply>;

pub trait RemoteHost {                   // two more defaulted methods:
    fn review_comments(&self, change: &ChangeId, since: Option<&ReadMarker>) -> Result<ReviewRead> { /* NotImplemented */ }
    fn reply_to_comment(&self, change: &ChangeId, comment: &CommentId, body: &str, key: &str) -> Result<PostedReply> { /* NotImplemented */ }
}
```

An absent `Option` and an unset `verified_absent` are omitted on the wire.
`ReplyRequest::term_scope` is the manager's ruling on this amendment: every write to a
public remote carries the same boundary control, so a reply takes the scope `change
describe` takes, defaulting to every registered private repository.

```
onevcs change comments <SESSION|URL> [--since <MARKER>] [--json]
onevcs change reply <SESSION|URL> --comment <ID> --key <KEY> [--body <TEXT> | --body-file <PATH>] [--label <LABEL>] [--verified-absent] [--json] [--term-scope <IDENTITY>]... [--term-scope-empty]
```

`<SESSION|URL>` is a session token or a change request's URL
(`https://<host>/<owner>/<name>/pull/<number>`, anything after the number ignored). A
URL needs no session and no registry, so both verbs work with a fresh `ONEVCS_HOME` on
a host that has never seen the change; a URL on a host other than `github.com` is
`Error::NotImplemented`, as a publication to one is. A session names its own open
change request, the one `onevcs change show` reports. `--json` prints the
`ReviewRead` or the `PostedReply` as one object; without it, the same fields as lines a
person reads, the marker last. `--label` and `--verified-absent` are the request's
fields, on the command line by the manager's ruling.

**Reading** returns every comment created or edited after the marker, and every comment
whose thread was resolved, unresolved or outdated since it, with the marker to pass
next time; with no marker it returns every comment. The GitHub transport is the one
`spike-review-loop` measured as the cheapest per change request that returns thread
ids, both flags and edits: **one GraphQL query per change request** — `reviewThreads`
(each thread's `id`, `isResolved`, `isOutdated`, `path`, `line`, and each comment's
`id`, `databaseId`, author, `body`, `url`, `createdAt`, `updatedAt`, `lastEditedAt` and
`replyTo`), `comments` and `reviews` — at page sizes of 50 threads × 50 comments, 100
conversation comments and 50 reviews, following every further page a change request
needs: each later page asks only for the connections that still have one, and a thread
of more than 50 comments is continued through `node(id:)` in the same document. It
costs one GraphQL point a page and no REST request, changed or unchanged. A review
whose body is empty and whose state is `commented` is not returned: it is the container
GitHub opens around review-thread comments — one for every thread reply, onevcs's own
included — and those are read as themselves.

**No conditional read decides `unchanged`.** GraphQL has no conditional request, and a
REST ETag is no change detector for review state: in the spike, resolving a thread left
every REST ETag at `304`, while a push that touched no comment turned one into a `200`.
So onevcs computes `unchanged` and the next marker itself from what the query returned:
the GitHub marker records each comment's last-seen `updatedAt`/`lastEditedAt` and each
thread's two flags, and names the change request it was read from — a marker from
another change request, or one this transport did not write, is refused by name.
`unchanged` is true exactly when a marker was given and nothing was returned.

**`cost`** reports what the host charged for the read, taken from each response's own
figures — GraphQL `rateLimit { cost }`, which every page asks for; for a REST call, its
`X-RateLimit-Used` keyed by resource and reset window — never from `GET /rate_limit`,
which the spike found reporting a different window from the one the calls were charged
against. The GitHub read makes no REST call, so its `rest_requests` is `0`.

**The reply marker.** Every reply body `reply_to_comment` posts ends with the hidden
line `<!-- onevcs:reply in-reply-to=<comment id> key=<key> [label=<label>] -->`, where
the comment id is the comment asked about and a label is a single token of letters,
digits and hyphens. Reading sets `ours` on any comment whose last non-empty line is
such a marker, and on nothing else, and returns it parsed in `reply_marker`, so a
consumer derives from the host alone which comment revision each of its replies answers
and how, and never mistakes its own reply for feedback even when the reviewer and the
token are one account. `ours` is never derived from the author, `authorAssociation` or
`viewerDidAuthor`: the spike read the reviewer's comment and onevcs's reply back with
the same login, `OWNER` and `viewerDidAuthor: true`, so a filter on authorship would
drop all of a solo reviewer's feedback. A marker missing its key, repeating a field, or
carrying a label that is not a token is not one.

**Idempotent posting.** Unless `verified_absent` is set, before posting
`reply_to_comment` reads the change request's comments for a reply whose marker
carries the same `key` — anywhere in the change request, whichever comment it answers,
since a key stands for one reply *(the manager's ruling on this amendment)*; when it
finds one it posts nothing and returns it with `existing: true`. So a caller that lost the answer to an accepted post —
it crashed, or its record was never written — calls again with the same key and gets
the reply that is already there, never a second one. Calls with the same change request
and key on one host are serialized: each holds an exclusive lock under `ONEVCS_HOME`,
keyed on the change request's canonical URL and the key, from its read of the replies
through its post, so two overlapping calls on one host post one reply and the second
returns it with `existing: true`. **The host offers no conditional create, so two calls
on different hosts at the same moment are not serialized and could each post.** This
weaker guarantee is the manager's ruling, under the same best-effort ruling as the
plan's driver claim, since only two drivers of one project at once would make such
calls. With `verified_absent` it posts with exactly one request and no read, still under
the lock, trusting the caller's read; a consumer uses it only right after a read that
showed no reply carrying the key. An empty body, an empty key, a key carrying
whitespace or an angle bracket (it could not be written into the marker), a comment id
of that shape, and a label that is not a single token are refused before the host is
asked anything.

**Replying** to a `ReviewThread` comment posts in that thread (`POST
repos/{owner}/{name}/pulls/{n}/comments/{id}/replies`, `threaded: true`). GitHub's
replies route answers a thread's first comment, so where the call read the change
request it posts against the first comment of the asked comment's thread — the marker
still names the comment asked about — and a `verified_absent` call posts against the
comment it names, so it must name a thread's first comment (the one a read reports in
that thread with no `in_reply_to`): one naming a reply inside a thread is refused by
name — GitHub refuses it as a parent it cannot find, in that same one request — saying
to address the thread's first comment or drop `verified_absent`, and nothing is posted
*(the manager's ruling on this amendment: exactly one request is kept, and this input
is refused rather than served with a read)*. A reply to a `Review` or `Conversation` comment posts a new
conversation comment (`POST repos/{owner}/{name}/issues/{n}/comments`) whose first line
is `Re: <link to the comment it answers>`, `threaded: false`: a review summary has no
thread a reply can join — the spike found all three host routes refusing it (404 on the
replies route, 422 on `in_reply_to`, `NOT_FOUND` from
`addPullRequestReviewThreadReply`). The route and the number the REST routes address a
comment by are read out of its node id — GitHub's current ids (`PRRC_`, `IC_`, `PRR_`
and the URL-safe base64 of a MessagePack `[0, repository id, database id]`) and its
older ones (the base64 of `<n>:<Type><database id>`) — which is what lets a
`verified_absent` reply be one request; an id that is neither is refused. A comment id
the read does not find on the change request is refused. It never resolves a thread.
The whole body, marker included, passes the public-remote boundary check
(`ReplyRequest::term_scope`) before anything is posted, and a refusal is the boundary's
`GateFailed` with nothing posted.

**Events.** Each call records exactly one event, in the Review phase, once the host has
answered — never for a call that failed, and emitting it never fails the call:
`review-comments-read` `{change_url, count, unchanged, marker_digest, cost:
{graphql_points, rest_requests}}` and `review-reply-posted` `{change_url, comment, reply, url, threaded,
key, existing}` — `existing: true` for a call that found the keyed reply and posted
nothing. The event never carries the marker itself, which grows with the change request:
`marker_digest` is the lower-case hex SHA-256 of exactly the marker the call returned —
64 characters whatever the read's size, so the envelope's 4096-byte bound on payload
text never cuts it, a paged read of several hundred comments included — and the call's
own result is where the marker is read from *(the manager's ruling on this amendment)*.
A change request named by its session records on that session's stream,
labelled with its identity; one named by URL records on a stream of its own,
`change-<the first twelve hex characters of the SHA-256 of its canonical URL>`,
labelled `change_url`, which `onevcs events` reads like any other.

**The testing crate follows.** `onevcs-testing`'s host keeps per-change review state:
`HostState::review_comments` (each change request's `HostComment`s — a `ReviewComment`
without `ours` and `reply_marker`, which are read out of the body as the real host's
are, plus the `revision` at which it last changed), `HostState::replies` (every reply
posted, as `Replied {change, comment, key, reply, threaded}`) and
`HostState::review_charges` (one `ReadCost` a read, defaulting to the measured one
GraphQL point and no REST request), so its state document is written at version 20; a
version 19 document reads as a host holding no review feedback. `Host::add_comment`,
`Host::edit_comment` and `Host::set_thread` are a reviewer's moves on it. Its read
marker is its own count of changes to one change request's feedback. The e2e fake `gh`
world answers exactly the GraphQL query and the two REST reply routes the GitHub
implementation reaches, with payload shapes taken from the responses `spike-review-loop`
recorded, and reports the measured charge by default — one GraphQL point a page — through
`rateLimit { cost }`, seedable per response.

Event kinds added: `review-comments-read`, `review-reply-posted`.

### Where each change request stands, read in one batch; a draft moved, and one the host closed, reopened

A team merges the bottom of a stack of review drafts on the host while the rest are
still in review, and only the host knows that happened. These operations read where
every draft stands in one query, record a person's merge into the root as the landing
it is, move a change request onto another base, and recover a draft the host closed
when its base branch was deleted — at a small, fixed share of the one GitHub token a
host shares. All are typed operations re-exported from the crate root. `ReadCost`,
`ReadMarker` and `ReviewRead` are the review amendment's, reused as they stand.

```rust
pub struct ChangeStandingsRequest {
    /// The identity (normalized origin) or a registered checkout path.
    pub repo: String,
    /// The root base: a change request merged into it is a landing.
    pub root: String,
    /// The change requests to read, by URL, all of that repository; any number.
    pub changes: Vec<Url>,
}
pub struct ChangeStanding {
    pub url: Url,
    /// The description as the host holds it, so a caller can rewrite one part of it.
    pub body: String,
    /// The branch the change request targets now, as the host reports it.
    pub base: String,
    pub head_branch: String,
    pub head: Sha,
    pub draft: bool,
    pub state: ChangeState,
    /// The required checks' verdict on `head`.
    pub checks: ChecksVerdict,
}
#[non_exhaustive]
pub enum ChangeState {                                   // serde: tag "state", kebab-case
    Open,
    /// `landing` is true exactly when `into` is the request's `root`; `merged_at` is the
    /// host's RFC 3339 merge time, None where it gave none (omitted when None).
    Merged { into: String, commit: Sha, landing: bool, merged_at: Option<String> },
    /// `base_deleted` is true when the branch it targets no longer exists on the origin.
    Closed { base_deleted: bool },
}
#[non_exhaustive]
pub enum ChecksVerdict {                                 // serde: tag "verdict", kebab-case
    Pending { waiting: Vec<String> },
    Passed,
    PassedWithSkipped { skipped: Vec<String> },
    Failed { failed: Vec<String> },
    NoneRequired,
}
pub struct ChangeStandings { pub standings: Vec<ChangeStanding>, pub cost: ReadCost }
pub fn change_standings(providers: &Providers, request: &ChangeStandingsRequest) -> Result<ChangeStandings>;

pub struct ReviewTarget { pub change: Url, pub since: Option<ReadMarker> }   // since omitted when None
pub struct ReviewStandingsRequest { pub repo: String, pub root: String, pub changes: Vec<ReviewTarget> }
pub struct ReviewStandings {
    pub standings: Vec<ChangeStanding>,
    pub reads: Vec<ReviewRead>,
    pub cost: ReadCost,
}
pub fn review_standings(providers: &Providers, request: &ReviewStandingsRequest) -> Result<ReviewStandings>;

pub struct RetargetRequest {
    pub repo: String,
    pub change: Url,
    pub base: String,
    /// A description written in the same request as the base change.
    pub body: Option<String>,                            // omitted when None
    /// Delete the previous base branch after the move — only one `reopen_change` restored.
    pub remove_restored_base: bool,                      // omitted when false
}
pub struct Retargeted {
    pub change: Url,
    pub from: String,
    pub to: String,
    pub outcome: RetargetOutcome,
    pub cost: ReadCost,
}
#[non_exhaustive]
pub enum RetargetOutcome { Retargeted, Unchanged }       // serde: kebab-case
pub fn retarget_change(providers: &Providers, request: &RetargetRequest) -> Result<Retargeted>;

pub struct ReopenRequest {
    pub repo: String,
    pub change: Url,
    pub restore_base_at: Option<Sha>,                    // omitted when None
}
pub struct Reopened { pub change: Url, pub restored_base: Option<String>, pub cost: ReadCost }
pub fn reopen_change(providers: &Providers, request: &ReopenRequest) -> Result<Reopened>;

pub struct PublishRequest {              // two more fields, both #[serde(default)], omitted when unset:
    pub defer_checks: bool,
    pub adopt: Option<Url>,
}
pub enum PublishOutcome {                // one more ending:
    ChangeReviewDraftUnchecked(Url),
}
#[non_exhaustive]
pub enum Error {                         // one more kind, rendered and exiting as `Invalid`:
    UnrecordedChangeHead { change: String, reason: String },
}

pub trait RemoteHost {                   // four more defaulted methods, each answering NotImplemented:
    fn change_standings(&self, root: &str, changes: &[ChangeId]) -> Result<ChangeStandings>;
    fn review_standings(&self, root: &str, changes: &[(ChangeId, Option<ReadMarker>)]) -> Result<ReviewStandings>;
    fn retarget_change(&self, change: &ChangeId, base: &str, body: Option<&str>) -> Result<ReadCost>;
    fn reopen_change(&self, change: &ChangeId) -> Result<ReadCost>;
}
```

`ChangeState::Merged::merged_at` is the manager's ruling on this amendment: a landing a
standings read finds is recorded with the host's merge time, and the batched query is
the only read that makes, so the time travels on the standing. `Error::UnrecordedChangeHead`
is the manager's ruling too (see **Deferred checks**). `PublishOutcome` gains a variant and
`PublishRequest` two fields; neither type is `#[non_exhaustive]`, so a consumer matching
the one or building the other with a struct literal adds them — the manager accepted that
break for this release.

```
onevcs change standings <REPO> --root <R> --change <URL> [--change <URL>]... [--review] [--json]
onevcs change retarget <URL> --base <B> [--body-file <PATH>] [--remove-restored-base] [--repo <R>] [--json]
onevcs change reopen <CHANGE> [--restore-base-at <COMMIT>] [--repo <R>] [--json]
onevcs publish <SESSION> --defer-checks --adopt <URL>
```

`onevcs publish` takes deferred checks as `--defer-checks` and `--adopt`, beside the options the earlier amendments gave it.

`--review` runs `review_standings`, and each change request is then named
`--change <URL>` or `--change <URL>=<MARKER>`, the marker an earlier read handed back; a
marker without `--review` is refused. `retarget` and `reopen` act in the repository
`--repo` names, or the one the URL names. `--json` prints the operation's value as one
object; without it, one line per change request a person reads, and the cost.

**One query per 50 change requests.** `change_standings` reads every named change request
through one aliased GraphQL query per 50 of them — each an alias of `repository {
pullRequest(number:) }` carrying its state, merge commit and time, base and head ref,
head oid, draft flag and body, the status-check rollup of its own last commit
(`commits(last: 1)`) with each context's `isRequired` for that change request, and
whether its base ref still exists — never a
REST request and never a call per change request, and reports `cost` from each
response's own `rateLimit.cost`. **Each distinct base's required set is read at most
once per call:** the first query of a call also reads the repository's declarations —
its active branch rulesets with the refs each applies to (`~ALL`, `~DEFAULT_BRANCH` and
`refs/heads/` patterns, include and exclude) and its classic protection rules with their
branch patterns — and every base a change request of the call targets, in that batch or
a later one, has its required set derived from that one read once and remembered for
the call: the required status checks of every active ruleset that applies to it, which
GitHub layers, and the required contexts of the one classic protection rule GitHub
applies to it — a rule naming the branch exactly over any pattern, and of those the one
created first (its `databaseId`), never a union of every matching rule. Both kinds of
pattern are read with GitHub's own semantics, `File.fnmatch` with `FNM_PATHNAME`: `*` and
`?` never cross a `/`, `**/` is zero or more whole segments and any other `**` crosses
them, and `[...]` / `[!...]` is one character of a class, never a `/`. A pattern that
cannot be evaluated so — one holding a brace, an escape, or a class that is empty or never
closes — where it could decide what applies to a base, leaves that base's required set
unknown, so a required check with no run reads `Pending` and never `NoneRequired`. No
alias reads its base's rules, so drafts sharing a base
never read them again, and no second call is made for them. Each change request reads
three connections — its last commit, that commit's rollup contexts, and the issues it
closes — and the declarations add 27 (25 rulesets of 25 rules, and the classic rules),
so a query of 50 asks for 177 nodes, which GitHub's published rule charges two points,
and one of 40 or fewer one point. A base the origin no longer holds has no declaration to apply,
so its verdict is read off the rollup's own marking, and declarations holding more than
one page are read as unknown rather than as a whole answer. The standings come back one
per change request asked about, in the order asked; every URL must be one of the
repository `repo` names, and one that is not is refused before the host is asked.

**The review read rides the same query.** `review_standings` reads every named change
request's standing *and* its review threads, comments and reviews in one aliased GraphQL
query per 150 change requests — each alias also carrying the review amendment's three
connections at its page sizes (50 threads × 50 comments, 100 conversation comments, 50
reviews) — and computes each change's `ReviewRead` through the review transport's own
computation from the same marker, so its comments, `unchanged`, `ours` and next marker
are exactly what `review_comments` answers. A change request whose feedback has a
further page is read whole through the review amendment's paged query instead, at that
read's own cost, so nothing is answered from part of it. Each `ReviewRead`'s own `cost`
is zero for a change answered from the batched query — the batch's charge is the whole
read's `cost` — and that paged read's charge for one that was not. `spike-quota-round`
measured the aliased review query at 6 points over 10 drafts and 3 over 5 (GitHub's
published rule over its 55 connections a change request — the last commit's among them
— and the declarations' 27: 5.77 and 3.02, rounded), and
the standings-only query at 1 point up to at least 10 drafts.

**The verdict reads as a publication's watch reads.** One classifier decides both: the
watch's own reading of a ready change's standing (`publish::checks_verdict`), applied
to the same rollup against the same declaration. A declared context with no run yet is
`Pending` naming it, `skipped` is never read as passed (`PassedWithSkipped`, naming it),
`cancelled` and `stale` are no verdict (`Pending`, naming them), a failure is `Failed`
naming the checks, and a base that requires nothing, by the host's complete answer, is
`NoneRequired`.

**The rollup is the pull request's own last commit's.** Every rollup this amendment reads
— `change_standings`, `review_standings`, `follow_checks` and `release_holdup` alike — is
read through the change request's own `commits(last: 1)`, in the repository that owns
the change request, never through its head ref. So a change request opened from a fork is
read exactly as one from the same repository: its head ref resolves in the fork, where
`isRequired(pullRequestNumber:)` names no pull request and GitHub answers `NOT_FOUND`,
while its last commit is the pull request's own and is marked for it. A change request
whose head branch was deleted reports its last commit's checks, each classified required
or not, as it did before the branch went — not none. A change request whose last-commit
connection is empty, or whose last commit has no rollup, has no checks; a connection
answered without its nodes, or a node without its commit, is refused (exit 2) as a rollup
answered without its contexts is.

**A landing is recorded.** A change request reported merged into `root` has its landing
written exactly as `publish::reconcile_late_merge` writes one: the publication checkout
fast-forwarded, the release baselines captured under the existing rules, and a
`change-merged` record carrying the host's merge time (`merged_at`) — whether or not this
host asked the host to land it and whether or not its registry holds a session for its
branch. The record goes on the stream that recorded the change request being opened
where this host has one, and otherwise on the change request's own stream,
`change-<the first twelve hex characters of the SHA-256 of its URL>`, labelled with the
identity and naming the branch — so `landing_status` then answers `yes` decided by the
recorded landing, and release correlation reads it. A landing already recorded for that
branch at the same commit is not written again. A change request merged into any other
branch records nothing.

**Retarget.** `retarget_change` reads the change request's standing, and is refused,
with nothing written, for a merged or closed change request and for a `base` the origin
does not hold (asked of the origin itself, through the publication checkout). It changes
the base on the host and writes `body` in the same request when given — one `PATCH` of
the pull request — and answers `Retargeted`; it writes nothing when the change request
already targets `base` and no `body` is given (`Unchanged`), and with a `body` writes the
body alone (`Unchanged`). The body passes the public-remote boundary check before
anything is written. It never changes the draft state: the standing is read again after
the write, and a draft state that changed — or a base other than the one asked for — is
an error. With `remove_restored_base`, it deletes the previous base branch after the move
(`git push --delete`, leased on the tip it read), and is refused when that branch is not
one `reopen_change` restored on this change request — a `change-reopened` on its own
stream naming it — or when the change request already targets `base`, so no base is left
behind. `cost` is the reads of the change request and the write; the boundary check's own
read of the repository's visibility is the boundary's, as it is for every write.

**Recovery of a draft the host closed.** Deleting a merged parent's branch through
GitHub's refs API **closes** the drafts based on it rather than retargeting them, and a
closed change request's base cannot be changed (`spike-quota-round`); deleting a change
request's own head closes it too. `reopen_change` reads the change request's standing
and is refused, with nothing written, unless it is closed and unmerged. Which branches
the origin holds decides the rest, asked before anything is written:

- **Head absent:** refused, naming the head and saying it must be restored — pushed back
  to the origin — before the change request can reopen. Nothing is written, whether or
  not the base exists.
- **Head and base both present:** it reopens the change request (one `PATCH` of its
  state) writing neither branch, reads its standing again, and is an error unless it is
  open and still a draft where it was one. `restore_base_at` given in this case is
  refused before any write, saying that the base exists. It returns `restored_base:
  None` — `"restored_base": null` in `--json` — and its `change-reopened` records
  `restored_base` and `at` as `null`, so `remove_restored_base` never deletes a base a
  plain reopen left in place.
- **Base absent:** `restore_base_at` is required, and refused when absent with nothing
  written. It pushes `restore_base_at` to the deleted base branch's name — through the
  boundary check, leased so that a branch created meanwhile is not replaced, fetching the
  commit by id first where the checkout does not hold it — reopens the change request
  (one `PATCH` of its state), reads its standing again, and is an error unless it is open
  and still a draft where it was one. It returns the restored branch, which the caller
  then retargets away from with `remove_restored_base`. The restoring push is the third
  that skips the `pre-push` hook, inside `preserve`'s exception: it lands nothing, and
  the commit was already on the origin. `spike-quota-round` measured it on GitHub at 2
  REST requests beyond the pushes, the draft ending open, a draft, and its diff its own.

**Deferred checks.** A publication with `defer_checks` and `adopt` of a change request
held for review — a `change-open` identity whose approvals are required — pushes, adopts
the change request `adopt` names without listing the host's change requests (never a
second), keeps it a draft, and returns `ChangeReviewDraftUnchecked(url)` with **no host
API call at all**: no lookup, no description write, no check watch, no lift. Its verdict
is read later through `change_standings` or `review_standings`. It records the push and
a `change-opened` naming the adopted change request, less the author only the host could
say, and no check-watch event. Because it asks the host nothing, which branch `adopt`
carries is read from this host's own newest record of it — a standings or
review-standings read that saw its head (kept under `$ONEVCS_HOME/change-heads/`, not
only in an event) or a `change-opened` a publication here wrote — *(the manager's ruling
on this amendment)*: it proceeds when that record names the session's branch, is refused
with nothing pushed (`Error::Invalid`) when it names another branch, and is refused with
nothing pushed as `Error::UnrecordedChangeHead` when this host holds no record, so a
caller can tell that from a mismatch and fall back to a standings read or a checked
publication. `defer_checks` without `adopt`, `adopt` without `defer_checks`, either with a
draft reason, under any other policy, or with an `adopt` of another repository is refused
with nothing pushed. Its push still passes the public-remote boundary check first, and
because it asks the host nothing the check reads the destination's visibility as this
host last recorded it — a rule's, or the host's answer at an earlier write — rather than
probing the host, and screens a hosted destination with no recorded answer. A
publication without either is unchanged.

**Events.** Each `change_standings` or `review_standings` call that returns emits one
`change-standings-read` `{repo, count, landed: [url], cost: {graphql_points,
rest_requests}}` on the repository's stream, `standings-<the first twelve hex characters
of the SHA-256 of its identity>`, labelled with the identity — `landed` naming the change
requests whose landing this call recorded. `review_standings` also emits one
`review-comments-read` per change request on its own stream, exactly as `review_comments`
records one for a change request named by URL. Each `retarget_change` call that returns
emits one `change-retargeted` `{change_url, from, to, outcome, body_written}`, and each
`reopen_change` call that returns one `change-reopened` `{change_url, restored_base, at}`
(both `null` for a reopen that restored no base),
both on the change request's own stream labelled with its URL and identity. A call that
fails emits none, and emitting never fails a call. All three are in the Review phase,
beside the review amendment's.

**The testing crate follows.** `onevcs-testing`'s host answers the four methods and
writes its state at version 21: `HostState::closed` (change requests closed unmerged),
`HostState::deleted_branches` (branches gone from the origin), `HostState::head_checks`
(each required check's state per head commit) and `HostState::ledger` — every host call
it answers, in order, as `HostCall {method, changes, charge}`, covering every method
`RemoteHost` declares, the review and reply methods included. A person's moves on it are
`Host::merge_by_person` (squash or merge commit, into the base the change request targets
at that moment, its head then kept or deleted — and when deleted, every open change
request based on it closed or retargeted onto the merged one's base), `Host::close_unmerged`,
`Host::retarget_by_person` and `Host::set_head_checks`. A charge is what GitHub charges
the call the real host sends: the standings query and the aliased review-and-standings
query by GitHub's published rule over their connections, the first of a call carrying
the declarations (one point per standings query of up to 50; 6 points over ten drafts and 3 over five for the review query, as
`spike-quota-round` measured), the per-change review read one point a page (as
`spike-review-loop` measured), a mutation one point, a REST request one, a conditional
request answered 304 nothing. The e2e fake `gh` world answers the same query and the two
`PATCH` routes, and keeps the same ledger of every call it answers.

Event kinds added: `change-standings-read`, `change-retargeted`, `change-reopened`.



### A read whose answer the caller already holds is not made again

**Recorded as the user's ruling, relayed by the manager** (plan node
`onevcs-quota-reads`). One busy review round of onepipeline's review-feedback rework
measured 171 GitHub quota units against a budget of 45, and about half of them were reads
this crate made inside one caller's work whose answer that caller already held, or that
the same call had already obtained. Three such reads are removed. Every refusal, guard
decision and published result stays what it was; only the number of host reads changes.

**A session whose caller merges the base itself.** Under `base_merge: on-conflict` the
only host read a continued or resumed branch's open makes is whether the base requires an
up-to-date branch (`RemoteHost::requires_up_to_date` — the base's rulesets, then its
classic protection), and its answer only ever merges a base that already merges cleanly.
A caller that merges a moved base itself — onepipeline's restack — says so on the
request, and an open carrying it makes no such read: a base that merges cleanly is left
for the caller, the branch opens at its tip, and the `base_merge` its `session-opened`
records is `skipped` saying the caller merges the base itself. A base that conflicts is
merged exactly as before — left for the session, or refused under `refuse_conflicts` — and
`base_merge: always` is unchanged. A request without the field behaves exactly as before.

```rust
// One declared type gains one field:
//   SessionRequest  pub caller_merges_base: bool          // serde default false; omitted when false
```

**The command line.** `session open` gains `--caller-merges-base`, which sets the field.

```
onevcs session open REPO [--branch B] [--branch-name N] [--branch-prefix P] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--label KEY=VALUE]... [--refuse-conflicts] [--caller-merges-base] [--worktree-of TOKEN] [--sealed-root DIR] [--from-bundle PATH]
```

**A reply reads the visibility this host recorded.** `reply_to_comment`'s public-boundary
check reads the destination's visibility as the deferred-check publication reads it — a
rule's declared visibility, else the host's answer recorded at an earlier write (one whose
`observation` and `visibility` are both known) — and probes the host only where neither is
there, recording what it learns for the next reply. So a round's replies to one registered
repository probe at most once between them. A destination recorded public is screened as
before, and one recorded private, or declared private by a rule, is let through unchecked
as before.

**A change request is read once per call.** GitHub's `find_changes` lists each change
request's draft state, title and body beside the fields it always read — one REST request
(`GET /repos/{owner}/{repo}/pulls`), at the same charge — and, inside one operation of this
crate's (a publication, a resumed publication, `session_change`, `describe_change`,
`ready_change`), the next `is_draft` or `change_description` of that change request on the
same host answers from it, once, rather than with another read of the change request; `change_description` asks the draft state
beside the description for the same reason. An answer is spent by the read it answers,
`ready_for_review` and `describe_change` forget what was listed about the change request
they wrote, and nothing listed is kept outside an operation or answered to another one: a
caller holding a `GitHub` and using it directly reads the host at every call, as before.
A publication that adopts an existing change request therefore reads it with one `gh pr
list` — not a list and then a view of its draft state — and `session_change` with one
rather than a list and two views.

**A held draft republished reads its change request twice, once on each side of its
push.** A publication holding a draft (`draft` set) over a change request the host already
has lists it before its push, which refuses a change open for review before anything is
pushed, and lists it again after the push, which is the authoritative read: a draft a
person lifted while the push ran ends as a pushed, unverified merge path naming the change
open for review (exit `1`), and one closed while it ran is replaced by a new draft. Each
listing answers that side's draft-state read, so neither is followed by a `gh pr view`.
That second read is kept on purpose — detecting the host moving during the push is worth
one listing — and it is the one exception to a change request being read once per call;
`a_held_draft_republication_reads_again_after_its_push_and_sees_the_host_move` in
`tests/e2e/change.rs` holds both cases. No public item is added.

Event kinds added: none.


### Several landings of one repository are read together

A view that re-reads the landing of every unlanded piece of work on each render —
onepipeline's attached run view, which never shows a stale landing — asks
`landing_status` once per piece, and each call loads the registry, resolves the
repository and reads this host's records from scratch, so a run with many open drafts
pays for that repetition on every render. One function is added that
answers several pieces of work of one repository from one such reading. It changes no
existing type, and `landing_status` keeps its signature and its answers:

```rust
/// One answer per reference, in the order given; each is what
/// `landing_status(reference, Some(repo))` answers for that reference over the same state.
pub fn landing_statuses(references: &[&str], repo: &str) -> Result<Vec<Result<Landed>>>;
```

`repo` is required, because what is shared is one identity's, and it takes every
spelling `landing_status`'s `repo` takes. Each reference takes the four spellings
`landing_status` takes and is narrowed to `repo` exactly as that call narrows one, so a
reference belonging to another identity is refused — as that reference's answer, not the
call's. **The registry is loaded once, and the repository resolved at most once per
spelling, however many references there are** — `repo` once and the identity it belongs
to once, which is once in all where `repo` is the identity key. The two are resolved apart because
the checkout a spelling selects need not be the one its identity selects, and the
identity's is what every reference is judged against, as `landing_status` judges it. The
event streams, the session records, the rules' provenance prefix, the repository's
base and the object store every copy borrows are read once; each reference is then
decided by the same tiers, from the same private decision, as `landing_status` decides it
alone, so the tier that decided each answer travels inside it and every `unknown` is the
same `unknown`. The call itself refuses only where every reference would have met the
same refusal: a registry that cannot be read, a repository nobody registered, or a state
root with no location. A shared read that fails is not kept, so the next reference
asks it again and meets the refusal its own `landing_status` would have met. Like
`landing_status`, it asks no host.

**Diagnostics.** Where `ONEVCS_RESOLUTION_DIAGNOSTICS` names a file, each repository
resolution a process makes appends one JSON line, `{"resolution": FORM}`, where FORM is
the spelling's form: `alias`, `path`, `identity-key`, `origin` (a URL) or `unregistered`.
A resolution answered from one the same read already made writes nothing. A line carries
no spelling, identity or path. An alias walks no filesystem path, so this file is how its
resolutions are counted beside the other forms'. A file that cannot be written gets a
warning on stderr and changes nothing about the read.

Event kinds added: none.


### A session reopens in the directory an earlier one of its identity worked in

A coding harness files each conversation under the directory it ran in, and every
session works in a directory of its own, so a later session on the same branch cannot
resume the earlier session's conversation. A request may now name an earlier, closed
session of the same identity, and the open places the new session in that session's own
directory: the same pool slot, or a run root at the same path. Nothing is copied, and
nothing outlives the session beyond what a session already leaves.

```rust
// Two declared types gain one field each, both serde default, omitted when None:
//   SessionRequest     pub worktree_of: Option<SessionToken>
//   Session            pub worktree_reuse: Option<WorktreeReuse>
// and the capacity read gains one, serde default, omitted when None:
//   WorkspaceCapacity  pub waiting_on: Option<SessionToken>
pub enum WorktreeReuse {                 // serde: tagged "outcome", kebab-case
    Reused { session: SessionToken, worktree: PathBuf },
    Declined { session: SessionToken, reason: String },
}
```

**The command line.** `session open` gains `--worktree-of`, which sets the field.

```
onevcs session open REPO [--branch B] [--branch-name N] [--branch-prefix P] [--base B] [--execution-checkout ALIAS] [--pool N] [--overflow N|unlimited] [--label KEY=VALUE]... [--refuse-conflicts] [--caller-merges-base] [--worktree-of TOKEN] [--sealed-root DIR] [--from-bundle PATH]
```

`worktree_of` names the earlier session by the token its open returned. `None` places the
session exactly as before, and its `Session` and `session-opened` carry no
`worktree_reuse`. With it set:

- **A pool slot.** Where the earlier session worked in slot `n`, the open takes slot `n`,
  swapping the branch in as taking a slot does. A broken slot `n` is recreated in place,
  as a placement recreates one. Where slot `n` no longer exists — after `onevcs pool
  prune`, say — it is cut again at the same path, provided the request's pool is at least
  `n` and fewer than that many slots stand.
- **A run root.** Where it worked in a run root under the identity's `runs/`, the new
  session's run root is cut at that same path, with its own clone, as a fresh run root is
  cut. `session close` removes a run root's worktree and leaves its clone for reclamation,
  so the path may still hold the earlier session's own leftover. That leftover is replaced
  by the new session's clone and worktree only where no open record names it, nothing
  holds its occupancy lease, and its clone carries no branch the request's execution
  checkout does not reach; `gate-logs/` stays, because `push` events name what is in it.
  Anything that fails a check is occupied.
- **Reaped as any session's is.** The new record names that directory as its own run
  root, so `session close`, `onevcs sweep` and every other reaping return the slot or
  remove the run root exactly as for any other session. The stored session record's
  shape is unchanged: the directory is the record's existing `run_root` and `slot`.

**Declined, with the reason.** Where the directory cannot be reused, the session is placed
exactly as a request naming no earlier session is, and `worktree_reuse` is `Declined` with
a reason naming the cause: no record of the named session on this host (or one this host
cannot read); a session of another identity; the named session still open; a slot bound
to a lender other than the request's execution checkout; a run-root path something else
occupies; a slot the identity's pool no longer admits, which includes a request whose pool
is `0`; or, for a run root on a pooled identity, an overflow that admits no run root now.
A pinned branch an open session holds is resumed as before, and the reuse is declined
naming that session.

**A slot another session holds is waited for, not declined.** Where slot `n` is held by an
open session — or by a live maintenance run — `workspace_capacity` over the same request
answers `admitted: false` and `admits: 0`, whatever else the identity has free, and
`waiting_on` names the open session holding it (`None` for a maintenance run). `session
open` refuses that request with `Error::PoolExhausted`, exit `4`, its reason leading with
the slot and its holder before naming every holder as that refusal always does. That is
how both already report an identity with nothing left, so a caller holding a node on
`admitted: false` holds this one too until the slot frees. `waiting_on` is what such a
hold reports, never a further input to whether it holds.

```json
{"outcome": "reused", "session": "s-0123456789ab", "worktree": "/abs/pool/1/worktree"}
{"outcome": "declined", "session": "s-0123456789ab", "reason": "session \"s-0123456789ab\" is still open in /abs/pool/1/worktree; its directory is reused only once it is closed"}
```

`Session` gains `worktree_reuse` and `SessionRequest` and `WorkspaceCapacity` a field each;
none is `#[non_exhaustive]`, so a consumer building one with a struct literal adds the field
— the break this release declares. `onevcs-testing`'s `Repository` keeps no directories
between sessions, so it answers every `worktree_of` with `Declined`.

Event kinds added: none.

`session-opened` carries `worktree_reuse`, the same object, where the request named an
earlier session.


### A change request nobody wants is closed saying why, and its branch deleted with it

A plan's node can be withdrawn after its draft change request was opened, and nothing
could close that draft without a person doing it on the host — which left change requests
open for work nobody wants and branches nobody cleaned up. A change request is now closed
through `onevcs` with a stated reason, and its head branch is deleted with it. The host
keeps the closed change request's commits, so the work stays recoverable from there.

```rust
pub struct CloseRequest {
    /// The identity (normalized origin) or a registered checkout path, as `ReopenRequest`'s.
    pub repo: String,
    pub change: Url,
    /// Why it is closed, posted on it as one conversation comment. Never blank.
    pub reason: String,
}
pub struct Closed { pub change: Url, pub outcome: CloseOutcome, pub branch: String,
                    pub branch_removal: BranchRemoval, pub cost: ReadCost }
#[non_exhaustive]
pub enum CloseOutcome { Closed, AlreadyClosed }      // serde: "closed" | "already-closed"
#[non_exhaustive]
pub enum BranchRemoval { Deleted, AlreadyGone }      // serde: "deleted" | "already-gone"
pub fn close_change(providers: &Providers, request: &CloseRequest) -> Result<Closed>;

pub trait RemoteHost {                   // one more defaulted method, answering NotImplemented:
    fn close_change(&self, change: &ChangeId, comment: &str) -> Result<ReadCost>;
}
```

```
onevcs change close <URL> --reason <TEXT> [--repo <R>] [--json]
```

`branch` is the change request's head branch. `--json` prints the operation's value as one
object; without it, one line a person reads, and the cost. `--repo` names the repository,
or the URL does.

- **An open change request.** One conversation comment carrying `reason` is posted, the
  change request is closed, its standing is read again to confirm it, and one
  `change-closed` `{change_url, branch, reason}` is recorded on the change request's own
  stream. Its head branch is then deleted everywhere this host holds it — the origin's
  copy, each registered checkout's and run clone's local copy, and any pool slot holding
  it, which is returned — by the deletion `onevcs reclaim --discard` performs on a kept
  branch whose work nothing landed: each local copy compared and deleted against the tip
  it was classified at, the origin's under a lease, and that deletion's own
  `branch-retired` record, mode `discard`. The one reason to keep a branch it admits
  beyond that deletion's is this change request itself, open or closed without merging.
- **A change request already closed.** `outcome` is `already-closed` and nothing is
  posted. A head branch this host or its origin still holds is deleted as above, so an
  interrupted close finishes and answers `deleted`; otherwise `branch_removal` is
  `already-gone`, and the call writes nothing at all.
- **Refused, with nothing written** — exit `2`, every one decided before the first write:
  a merged change request; a blank `reason`; a head branch an open session holds, naming
  it; and a head branch the deletion would keep for any reason but its work being
  unmerged or this change request — checked out in a registered checkout, a worktree over
  it dirty, a live holder, a read that failed — naming the class and reason it is kept
  for.

`RemoteHost::close_change` posts `comment` as one conversation comment and then closes the
change request without merging; it is never sent twice by the waiting host, because a
comment that landed would be posted again. On GitHub it is one REST `POST` of
`repos/{owner}/{repo}/issues/{n}/comments` followed by one `PATCH` of
`repos/{owner}/{repo}/pulls/{n}` setting `state=closed`, charged `rest_requests: 2`, the
same shape as `reopen_change`'s one `PATCH`. `onevcs-testing`'s `MemoryHost` records the
comment as a conversation comment by the authenticated user and closes the change request
as `close_unmerged` marks one, refusing a merged or already-closed one as the host does.
The comment is held to the public boundary before it is posted, as a description is.

```json
{"change": "https://github.com/acme-corp/widgets/pull/7", "outcome": "closed", "branch": "feature/withdrawn", "branch_removal": "deleted", "cost": {"graphql_points": 2, "rest_requests": 2}}
```

Event kinds added: `change-closed`.

## Prepared direct operation progress (#388)

The following additive public APIs are re-exported from `lib.rs`. Their authoritative
Rust declarations live in `ops.rs` and `stream.rs`.

```rust
pub enum DirectOperation {
    PublishBranch { repository: String, branch: String },
    Recover { repository: String, branch: String },
    Integrate { repository: String },
}
pub struct OperationHandle { /* opaque, cloneable invocation identity */ }
impl OperationHandle {
    pub fn prepare(operation: &DirectOperation) -> Result<Self>;
    pub fn open(id: &str) -> Result<Self>;
    pub fn id(&self) -> &str;
}
pub struct OperationEvents { /* opaque cursor */ }
impl OperationEvents {
    pub fn open(operation: &OperationHandle) -> Result<Self>;
    pub fn resume(operation: &OperationHandle, cursor: &str) -> Result<Self>;
    pub fn read(&mut self) -> Result<Vec<Envelope>>;
    pub fn cursor(&self) -> String;
}
pub fn publish_branch_in_operation(providers: &Providers<'_>, request: &BranchPublishRequest, operation: &OperationHandle) -> Result<PublishOutcome>;
pub fn recover_in_operation(providers: &Providers<'_>, request: &RecoverRequest, operation: &OperationHandle) -> Result<PublishOutcome>;
pub fn integrate_in_operation(request: &IntegrateRequest, operation: &OperationHandle) -> Result<Integration>;
#[non_exhaustive]
pub enum Significance { Milestone, Blocker, Progress }
```

Preparation reserves a unique invocation without git or host side effects. Repository
selectors are normalized registered identities; branches are nonempty. Integration
matches the actual cwd identity. Only the matching additive entry point can claim a
handle, exactly once; mismatched selectors, unknown handles and repeated claims refuse
before git or host side effects. Concurrent preparations with identical selectors remain
distinct. Handles can be opened before execution and after return or writer death.

The operation reader starts at the first event, returns only new complete envelopes in
append order (including unknown future kinds), and advances only through returned
records. Empty reads make no completion claim. Resume validates cursor pairing and
record boundaries. Every emitted invocation event carries string `identity` and
`operation_id` labels, including child gate and merge records. Operation storage is
private; consumers use this reader rather than deriving paths. Existing synchronous
entry points, session readers and CLI operands retain their behavior; existing event
stores remain authoritative beside the new invocation store. After a crash complete
records remain readable; the engine determines death.

Significance is a reserved textual label and travels as a kebab-case string in
`Labels.extra`, beside the existing phase,
without a new strict envelope field. `MatchFields.significance: Option<Significance>`
is optional and omitted when absent. **This matcher field addition breaks exhaustive
Rust struct literals and requires a pre-1.0 minor release (`feat!`).**
The approved `BaseArrived` addition also widens the exhaustive `EventKind` enum. Legacy unstamped
records mean progress for significance matching through the `EventStream` reader/filter
adapter; direct `EventFilter::matches` on a raw unstamped envelope does not apply that
default. Labels serialization and legacy round-trip bytes stay unchanged. Invalid stamps
report an error. Every operation record requires a producer stamp; the unstamped
legacy default applies to existing session streams.
Consumers use the producer's stamp, including unknown future kinds, rather than a kind
list. The engine provides the final-result milestone and the death blocker; a onevcs
step completion is progress, not a second final result.

Event kinds added: `base-arrived`.

For local publication and integration, `base-arrived` records one actual base arrival
per invocation with `{base, commit, branches}`, where branches are ordered. A hosted
landing records `change-merged` with its existing payload and never also records
`base-arrived`. Merge-step detail remains `merge-completed` progress.

The producer classification table is exhaustive over current kinds:

| Kinds | Ordinary classification | Typed conditional result |
| --- | --- | --- |
| change-opened, change-drafted, change-merged, base-arrived | milestone | One actual base arrival, not each train member or merge step |
| checks-settled | blocker | milestone for passed or passed-with-skipped |
| sync-conflict, draft-kept-for-review | blocker | A conflict or a required person |
| worktree-provision-failed | attention | The hook failed and the session opened anyway |
| worktree-provisioned | progress | The hook exited 0 |
| change-check | progress | blocker for a required failed or no-verdict check (including timed-out, action-required, cancelled, stale); attention for a failed or no-verdict check that is not required |
| gate-run | progress | blocker for failed or no-verdict; passed and passed-with-skipped remain progress |
| stack-base-assembled | progress | blocker for conflicted or refused; created, advanced, unchanged remain progress |
| base-merge | progress | Current decision records are merged, skipped or deferred; typed failures use the universal override below |
| release-probed | progress | blocker for not-answered; released and no-release remain progress |
| branch-retired | progress | blocker for incomplete retirement; successful retirement remains progress |
| session-opened, session-closed, commit-preserved, branch-preserved, branch-replaced, push, draft-lifted, draft-lifted-early, merge-armed, publication-resumed, host-wait, merge-queued, merge-completed, recovery-attested, release-acknowledged, release-observed, branch-superseded, review-reply-posted, change-retargeted, change-reopened, change-closed, fetch, lock-wait, lock-acquired, change-described, review-comments-read, change-standings-read, remote-calls | progress | Ordinary success or running |

Required check significance uses the watch's existing cached declaration, falling
back to the host's per-check marking only when that declaration is unavailable.
Original check payloads remain unchanged and no additional host read is made.

For every kind, typed failure or refusal overrides its ordinary classification to
blocker, including for base-merge. The current producer emits no failed base-merge
event: real merge conflicts arrive as sync-conflict, stamped blocker and visible in
the manager's milestone/blocker view. The universal typed-failure override is held
to the producer function by the exhaustive contract test, while the actual conflict
path is proven by the real-git operation journey.
Lock waits requiring no person remain progress. Retired recognized kinds
remain readable and inert. Errors with no onevcs event become the engine's
landing-refused blocker; no per-check evidence is fabricated.

## Check visibility: attention, late checks, and what holds a release

Four additions, each additive inside `v: 1` and the current surface, so consumers adopt
them with a plain minor release. The Rust types below are re-exported from the crate
root and are the one source this section and every consumer are held to.

**1. A fourth significance class, `attention`.**

```rust
#[non_exhaustive]
pub enum Significance { Milestone, Blocker, Progress, Attention }
```

`attention`, serialized `"attention"`, means a person should look and it blocks
nothing. The `change-check` row of the producer classification table above is:
`blocker` for a required check whose state is `failed` or `no-verdict` (unchanged);
`attention` for a check that is not required whose state is `failed` or `no-verdict`;
`progress` otherwise. Requiredness is decided exactly as before — the watch's cached
declaration, falling back to the host's per-check marking. No other kind's
classification changes, and `attention` feeds no decision: the watch's verdict,
`checks-settled`, the gate run, the draft lift, arming a merge and every refusal read
only required checks, exactly as before. `MatchFields.significance` admits
`attention`. **A reader built before this release refuses an `attention` stamp**
("Invalid stamps report an error"), so the engine and the browser view adopt it
together.

**2. `url` on every `change-check` payload.** The payload gains `url`: the check's
address on the host (`Check.url`) as a string, or `null` where the host reported none
(see the `change-check-payload` example). Every other payload field is unchanged.

**3. `follow_checks`: checks read after the watch ended.** The publication watch stops
reading once the required checks stop blocking, so a check still running then was never
recorded.

```rust
pub struct FollowChecksRequest {
    /// The identity (normalized origin) or a registered checkout path.
    pub repo: String,
    /// The root base, as `ChangeStandingsRequest::root`.
    pub root: String,
    /// Each change request to read, with the head commit whose checks are followed.
    pub changes: Vec<FollowedHead>,
}
pub struct FollowedHead { pub change: Url, pub head: Sha }
pub struct FollowedChecks { pub changes: Vec<FollowedChange>, pub cost: ReadCost }
pub struct FollowedChange {
    pub change: Url,
    pub head: Sha,
    /// Every check the host reports on `head`, `required` as the base's declaration decides.
    pub checks: Vec<Check>,
    /// True while any check on `head` has not settled.
    pub outstanding: bool,
    /// True when the change request's head on the host is no longer `head`; then `checks` is empty.
    pub superseded: bool,
    /// How many `change-check` records this call appended.
    pub recorded: u32,
}
pub fn follow_checks(providers: &Providers, request: &FollowChecksRequest) -> Result<FollowedChecks>;
// RemoteHost, defaulted to Error::NotImplemented as earlier additions are:
fn follow_checks(&self, changes: &[(ChangeId, Sha)]) -> Result<FollowedChecks>;
```

It reads every named change request through the same batched GraphQL query
`change_standings` sends — one query per 50 change requests, each base's required set
read at most once per call, no REST request, `cost` from each response's own
`rateLimit.cost` — and fetches no check log. For each change request whose session this
host recorded (the stream holding its `change-opened`), it appends a `change-check` to
that session's own stream, as the standings read appends `change-merged` after a session
closed, for every check on `head` whose `(status, conclusion, started_at)` differs from
the latest `change-check` that stream already holds for that check name: the same
payload (with `url`), the same `review` phase, the same significance table. A check the
watch already recorded in that state is not recorded again, so repeated calls record
each transition once. A change request with no session on this host is answered and
records nothing; a superseded head records nothing. The query asks each rollup's
`contexts(first: 100)` for its `pageInfo { hasNextPage }` beside its nodes, which
`change_standings` selects and does not read. Because this read answers every check on
`head`, a head carrying more checks than that one page, or a rollup answered without its
contexts or without saying whether it holds them all, is refused (exit 2) rather than
read as fewer checks.

```
onevcs change follow-checks <REPO> --root <R> --change <URL>=<SHA> [--change <URL>=<SHA>]... [--json]
```

prints the operation's value as `change standings` does. `RemoteHost::follow_checks` is
implemented for GitHub and for `onevcs-testing`'s host, whose follow read is a reading of
its scripted checks (`HostState::check_readings`, state version 25) — so a check can
conclude after a given number of readings — and is charged 1 GraphQL point per 50
change requests, as GitHub charges the query.

**4. `release_holdup`: what is holding the next release.** A rule of the host's
release-targets file (`$ONEVCS_HOME/releases.yml`) may carry an optional key beside its
`match:`, for example `release_change: {head: "release-plz-*"}`. `head` is a glob (`*` matches any run of characters, `?` one) over the head branch
names of the change requests the repository's release tool opens; it names no
particular tool. The file's `VERSION` and existing keys are unchanged, and an older
`onevcs` ignores the key, since nothing in that reader denies unknown fields. An empty
or whitespace-bearing `head` is refused, naming the file and the rule.

```rust
pub struct ReleaseHoldup {
    pub identity: String,
    /// False when no rule gives this identity a `release_change`; then nothing is read and `changes` is empty.
    pub declared: bool,
    /// Each open change request into the identity's base whose head branch matches the glob, oldest first.
    pub changes: Vec<ReleaseChange>,
    pub cost: ReadCost,
}
pub struct ReleaseChange {
    pub url: Url,
    pub head_branch: String,
    pub head: Sha,
    pub draft: bool,
    /// Every check on `head`, `required` as the base's declaration decides, with `url`.
    pub checks: Vec<Check>,
    /// The required checks' verdict, by the one classifier the watch and the standings read use.
    pub verdict: ChecksVerdict,
}
pub fn release_holdup(repo: &str) -> Result<ReleaseHoldup>;
```

It costs at most two GraphQL queries: one listing the open change requests by head
branch name with the repository's default branch (the identity's base), and, only when
one matches, one aliased read of the matches' check rollups with the base's
declarations — the standings read's own shape. Like `release_status`, it takes no
`Providers` and reads the host through the `gh` seam, so `ONEVCS_GH` replays it. It
records no event. Oldest first is ascending number, the order the host numbers change
requests in as they open. A listing of more than one page, or more than 50 matches, is
refused rather than read in part, and so is a match whose rollup is not every check on
its head, as `follow_checks` refuses one.

```
onevcs release holdup <REPO> [--json]
```

The human form names each change request, then each failing or no-verdict check as
`<name> (required — blocks the merge)` or `<name> (not required — does not block)`,
with its address.

## Repository-declared pool maintenance

<!-- repository-maintenance-summary:start -->
`onevcs.toml` at the repository root declares `schema_version = 1` and optional
`[pool.maintain]`: required non-empty `command` argv with a non-empty program,
optional `timeout` using the workspaces `Span` grammar (default `30m`). Version 1
refuses unknown keys and tables; later versions ignore unknown keys. Missing or
non-integer versions are refused with the document and line.

Resolve from the publication checkout on its base branch, never a slot or session:
repository command first, then the matching host workspaces rule or `default:` when
the file or table is absent, otherwise nothing. Unreadable files or checkouts block
fallback. onevcs has no default command and knows no build tool or output layout.
Use `onevcs pool declaration PATH [--json]` to validate a root or file without
registration. Example argv: `["scripts/maintain-slot.sh", "--flag"]`.

`PoolStatus.maintenance` reports declared, host-rule, undeclared or unreadable;
its JSON fields are `source`, `from`, `command`, `timeout`, `reason` (unused fields
null). `IdentityOutcome::MaintenanceUnreadable { reason }` runs nothing.
`SlotOutcome::Ran.disk: Option<SlotDisk>` reports allocated `before_bytes` and
`after_bytes`, counting each inode once and following no symlink, inside the claim
around the command even on failure. Measurement errors warn and leave disk null
without changing the outcome; `duration_ms` times the command alone. Human slot
lines append `, worktree <before> → <after>` in sweep's byte format.
<!-- repository-maintenance-summary:end -->

A repository tracks `onevcs.toml` at its root, with `schema_version = 1` and
optional `[pool.maintain]`: required `command = ["scripts/maintain-slot.sh", "--flag"]`
and optional `timeout = "30m"` (the workspaces `Span` grammar, default 30m).
The argv must name a non-empty program. Version 1 refuses unknown keys and tables;
later versions ignore unknown keys. Missing or non-integer versions are refused,
with document and line. `onevcs pool declaration PATH [--json]` reads a root or file
without registration; no maintenance table prints none declared (JSON `null`).

Every `pool maintain` pass and `pool status` resolves maintenance from the registered
publication checkout on its base branch, never from a slot or session branch:
repository declaration first, then the matching host workspace rule or `default:`
when the file or table is absent, otherwise nothing. An unreadable declaration or
publication checkout blocks fallback. onevcs has no default command and knows no
build tool or output layout.

`PoolStatus.maintenance` reports `MaintenanceSource`: declared (document and command),
host-rule (host layer and command), undeclared (directory searched), or unreadable
(reason). JSON carries `source`, `from`, `command`, `timeout` and `reason`, with
unused fields null. Human status reports the command, timeout and source, or none
or unreadable. `IdentityOutcome::MaintenanceUnreadable { reason }` serializes as
`{"maintenance-unreadable":{"reason":"..."}}`; `NoMaintainCommand` means neither
layer declares maintenance.

`SlotOutcome::Ran.disk: Option<SlotDisk>` holds `before_bytes` and `after_bytes`:
allocated blocks of the whole worktree, counted once per inode without following
symlinks, measured inside its claim around the command regardless of its outcome.
Measurement failures warn naming the slot and leave disk null without changing the
command outcome. The human slot line appends `, worktree <before> → <after>` in the
sweep byte format. `duration_ms` still measures the command alone.

```rust
// onevcs::repository_config
pub const FILE: &str = "onevcs.toml";
pub fn read_repository_maintenance(path: &Path) -> Result<Option<Maintenance>>;
pub fn validate_repository_config(document: &str, origin: &str) -> Result<Option<Maintenance>>;
pub enum MaintenanceSource {
    Declared { document: PathBuf, maintenance: Maintenance },
    HostRule { from: String, maintenance: Maintenance },
    Undeclared { looked_in: PathBuf },
    Unreadable { reason: String },
}
pub struct SlotDisk { pub before_bytes: u64, pub after_bytes: u64 }
```

## Repository-declared publication policy

A repository may state its own default publication policy in the same `onevcs.toml`
at its root, so that a newly registered repository publishes the way its owner
intends on every host, with a host's rules-file rule left as the override where one
host must differ. This section is the statement every consumer restates from.

```toml
schema_version = 2

[policy]
publication = "change-auto"   # local-direct | change-open | change-auto | change-direct
approvals = "none"            # none | required
base_merge = "on-conflict"    # optional: always | on-conflict

[policy.drafts]               # optional
disabled = false
warn_on_early_lift = true

[policy.checks]               # optional
wait_seconds = 3900           # above 0, at most 1000000000
```

**Parsing.** `[policy]` is read at `schema_version = 2` and later. Every key is
optional, and each is spelled, and admits, exactly what the same key admits on a
rules-file rule, because each is read into the type that rule's field is read into:
`publication` is a `MergePolicy` (`local-direct`, `change-open`, `change-auto`,
`change-direct`), `approvals` an `Approvals` (`none`, `required`), `base_merge` a
`BaseMerge` (`always`, `on-conflict`), `[policy.drafts]` a `Drafts` (`disabled` and
`warn_on_early_lift`, each a boolean), and `[policy.checks]` a `Checks` whose
`wait_seconds` is a `WaitSeconds` (finite, above 0, at most 1000000000). Inside
`[policy]` and its subtables an unknown key is refused by name with the document and
line, and so is a value the field's type refuses. `visibility` and `match` are refused
by name, with the document and line, as keys only a host's rule may carry. A
version-1 document keeps version 1's strictness, so `[policy]` there is refused as an
unknown key, with the document and line. The `[pool.maintain]` reading is unchanged at
every version: a version-2 document with both tables maintains exactly as the same
document without `[policy]`, and onevcs releases that predate this section read a
version-2 document as version 1 with unknown keys ignored.

**Where it is read.** From the identity's registered publication checkout root, on its
base branch — the place the pool-maintenance declaration is read — and never from a
session's or slot's branch, so a session that edits `onevcs.toml` does not change the
policy its own publication resolves. No `onevcs.toml` there, or one with no
`[policy]`, is *undeclared*. Every other failure is *unreadable*: a document or
publication checkout that cannot be read, a publication checkout that is not on its
base, and a TOML or schema refusal.

**Precedence, per field.** For `publication`, `approvals`, `base_merge`,
`drafts.disabled`, `drafts.warn_on_early_lift` and `checks.wait_seconds`, the value is
the first matching rule's where it sets the field, else the declaration's where it
sets it, else the rules file's `default:`, else the shipped default where the key has
one. A rule naming only some fields decides only those, so a declaration setting
`publication` and a rule setting `approvals` resolve each from its own layer. Where
neither a rule, the declaration nor `default:` sets `base_merge` it is derived from the
resolved `publication`, and the green-draft row is derived from the resolved
`publication` and `approvals`, as before. A resolved pair of `approvals: required` with
a publication that merges without an approval (`local-direct`, `change-direct`) is
refused, naming the layer each came from. `visibility` still comes from the rules
alone. `ONEVCS_CHECKS_TIMEOUT_SECONDS` still outranks every layer of the wait.

**Unreadable never falls back.** Every resolution of an identity whose declaration is
unreadable fails, naming the document and the reason: a publication, a
`publish-branch` and a session open refuse rather than publish under a rule or the
default, and so do `register`, `resolve` and `repos --audit-gates`.

**Reporting.** `onevcs rules check <repo>` keeps every line it printed before and each
field line's shape `<field>: <value> (from <source>)`. A field the declaration decided
reads `(from the repository declaration <absolute path of onevcs.toml>)`; the other
sources are unchanged (`rule <n>`, `the default`, `the shipped default`, `publication
<policy>`, `ONEVCS_CHECKS_TIMEOUT_SECONDS`). Right after `matched:` it prints one line:

```text
declaration: declared in <absolute path of onevcs.toml>
declaration: none in <publication checkout directory>
declaration: unreadable: <reason, naming the document>
```

In the unreadable case it prints no field line — any value would be one this identity
does not publish under — says on stderr that every publication of it refuses, and
exits `1`. Consumers parsing the field lines read the value as the first word and
accept any one parenthesised source after it.

**Library surface.** `ResolvedPolicy` carries the declaration a resolution read, and
each `*_from` string names it in the words above. `RulesCheck` reports the declaration
in every state, and carries no policy or release facts where it is unreadable.

```rust
// onevcs::PolicyDeclaration
pub enum PolicyDeclaration {
    Declared { document: PathBuf },
    Undeclared { looked_in: PathBuf },
    Unreadable { reason: String },
}
// onevcs::ResolvedPolicy gains:
//   pub declaration: PolicyDeclaration,      // never Unreadable: that resolution fails
// onevcs::RulesCheck gains `pub declaration: PolicyDeclaration`, and its
//   pub policy: Option<ResolvedPolicy>,      // None exactly where Unreadable
//   pub release: Option<ReleaseFacts>,       // None exactly where Unreadable
```

## Read-only host queries: `onevcs host`

Four queries answer, as JSON, the version-control questions a CI/CD time budget asks of
GitHub: which merged pull requests a release carries, which checks a pull request finally
ran, which workflow runs GitHub recorded at a commit, and which jobs a run's latest attempt
ran. The **selection rules live here**, so no consumer re-derives them; the queries carry no
budget arithmetic — no durations, counts, maxima or thresholds — and name no particular
repository. This section is the cross-repository statement of the surface; the Rust answer
types in `onevcs::host_query` are what `host schema --json` is generated from, and
`tests/golden/host-schema-v1.json` is its checked-in copy.

```
onevcs host release-changes --repo OWNER/NAME --tag TAG [--previous-tag TAG] [--json]
onevcs host change-checks --repo OWNER/NAME --change NUMBER --head SHA [--merged-at TIMESTAMP] [--json]
onevcs host commit-runs --repo OWNER/NAME (--commit SHA | --tag TAG) [--event EVENT]... [--json]
onevcs host run-jobs --repo OWNER/NAME --run ID [--json]
onevcs host schema --json
```

**Common to the four queries.**

- **Output.** One JSON document on stdout, the only form an answer takes (`--json` is
  accepted and changes nothing), carrying `"schema_version": 1` and
  `"repository": "OWNER/NAME"`. Timestamps are GitHub's RFC 3339 UTC strings, passed
  through unchanged.
- **Absence is explicit, never an omission.** Every key is always present. A list is `[]`
  only when GitHub answered and recorded none; a field is `null` only where this section
  says so. A read that failed is never reported as an empty list: it is an exit 1.
- **The state root is untouched.** The queries open no registry, rules file, lock, session
  or event store, read and write nothing under `$ONEVCS_HOME`, need no registered checkout,
  and run from any directory. A `$ONEVCS_HOME` that is absent, empty, or holds a registry
  at an older schema that any other verb would migrate is left exactly as it was.
- **Authentication.** The token is `GITHUB_TOKEN`, else `GH_TOKEN`, and is handed to `gh`
  as `GH_TOKEN`. With neither set and non-empty, the query exits 1 saying to set one,
  without invoking `gh`. The token needs `actions: read`, `contents: read` and
  `pull-requests: read`.
- **The host.** Every read is `gh api` through the `gh` seam, so **`ONEVCS_GH` names the
  program standing in for `gh`, as for every other verb — the supported way to replay
  recorded responses.** It is invoked as `gh api --include --method GET <request>` and must
  print the status line, the headers and the body as `gh` does, and exit non-zero with an
  error status. `gh` must be on `PATH` otherwise.
- **Pagination.** Every list is read at `per_page=100`, following the `Link` header's
  `rel="next"` URL — its path and query handed to `gh` verbatim, so `gh` sends it to the
  host it sends every other request to — until it is whole or, where a query says so, until
  it has what it needs.
- **Cost.** Every answer carries `cost`:
  `{"graphql_points": 0, "rest_requests": <integer>, "requests": [<request>, ...]}`, the
  shape of the review read's `ReadCost` plus the list. `requests` lists every REST request
  the query made, in order, each as the path and query string it asked for (`repos/...`,
  and for a followed `Link` the URL's own path and query, such as `repositories/<id>/...`);
  `rest_requests` is its length. No request is made that a query's reads below do not name.
  **A query that fails reports its cost too**: every request it made, the failing one
  included, so a paginated read refused on a later page still counts the pages before it;
  a query refused before its first request (no token, an argument refused) costs
  `{"graphql_points": 0, "rest_requests": 0, "requests": []}`.
- **Exit status.** `0` answered. `2` an invalid invocation: clap's usage error, or `--repo`
  not `OWNER/NAME`, `--change` or `--run` not a positive integer, `--commit` or `--head` not
  40 hex characters, `--merged-at` not an RFC 3339 timestamp. `1` everything else, with
  one line on stderr naming the reason and the API path: no token, `gh`
  missing or failing, an API error status (a 404 says the tag, comparison, run or commit was
  not found), or a response missing a field this section reads. On exit 1 stdout carries
  one JSON object, `{"reason": "<reason>", "cost": {"graphql_points": N, "rest_requests":
  N, "requests": [...]}}`: `reason` is the stderr line without its `onevcs: ` prefix, and
  `cost` is serialized exactly as an answer's is. This holds for every `onevcs host` query
  that answers through it — `runs`, `run-artifacts` and `artifact` included.

**The objects.** A **run**: `id`, `workflow_id`, `workflow_name` (GitHub's `name`), `event`,
`head_sha`, `head_branch` (or `null`), `run_attempt`, `status`, `conclusion` (or `null`),
`created_at`, `run_started_at` (or `null`), `updated_at`. A **job**: `id`, `run_id`,
`run_attempt`, `name`, `workflow_name`, `status`, `conclusion` (or `null`), `runner_name`
(`null` where GitHub reports none or an empty name, so a job cancelled before a runner took
it has `null`), `runner_os` (`"Linux"`, `"Windows"` or `"macOS"`, from the first of `labels`
beginning `ubuntu`/`linux`, `windows` or `macos` case-insensitively, else `null`), `labels`,
`created_at`, `started_at` (or `null`), `completed_at` (or `null`). A **change**: `number`,
`title`, `state`, `base_ref`, `head_sha` (its last head commit), `created_at`, `merged_at`
(or `null`), `merge_commit_sha` (or `null`). No other field of GitHub's responses is
reported.

Every answer's keys, and every object's, in the order an answer writes them, with the
fields that may be `null` — held to the generated schema by
`tests/contract.rs::the_host_query_amendment_names_the_fields_the_schema_carries`:

```json
{
  "release-changes": ["schema_version", "repository", "tag", "commit", "previous_tag", "previous_commit", "commits", "changes", "cost"],
  "change-checks": ["schema_version", "repository", "change", "runs", "cost"],
  "commit-runs": ["schema_version", "repository", "commit", "events", "runs", "cost"],
  "run-jobs": ["schema_version", "repository", "run_id", "jobs", "cost"],
  "run": ["id", "workflow_id", "workflow_name", "event", "head_sha", "head_branch", "run_attempt", "status", "conclusion", "created_at", "run_started_at", "updated_at"],
  "job": ["id", "run_id", "run_attempt", "name", "workflow_name", "status", "conclusion", "runner_name", "runner_os", "labels", "created_at", "started_at", "completed_at"],
  "change": ["number", "title", "state", "base_ref", "head_sha", "created_at", "merged_at", "merge_commit_sha"],
  "commit": ["sha", "change"],
  "change-label": ["number", "head_sha", "merged_at"],
  "cost": ["graphql_points", "rest_requests", "requests"],
  "nullable": {
    "run": ["head_branch", "conclusion", "run_started_at"],
    "job": ["conclusion", "runner_name", "runner_os", "started_at", "completed_at"],
    "change": ["merged_at", "merge_commit_sha"],
    "commit": ["change"],
    "change-label": ["merged_at"]
  }
}
```

**`release-changes`** — the merged pull requests a release tag carries, in three reads in
the common case.

1. **The releases listing** (`releases?per_page=100`), newest first, paged only until `TAG`
   and the previous tag are both found. The previous tag is `--previous-tag`, else the first
   release after `TAG` in the listing's own order that is published, not a draft, and whose
   tag has the same `<prefix>MAJOR.MINOR.PATCH` form (the prefix is everything before the
   version, such as `v`) with a lower version; paging stops as soon as it is found. With none
   it exits 1 naming `--previous-tag`. For a repository that releases one line at a time
   this is the highest lower version; one that publishes an older line after a newer one
   names `--previous-tag`. With `--previous-tag` given this read is skipped.
2. **The comparison** `compare/<previous>...<tag>?per_page=100`. `commits` lists every
   commit of it, oldest first, as `{"sha", "change"}`; `commit` is its last commit — the
   commit the tag names, an annotated tag dereferenced by GitHub, never a tag object — and
   `previous_commit` is its base commit.
3. **The closed pull requests** (`pulls?state=closed&sort=updated&direction=desc&per_page=100`),
   paged only until every commit of the range is mapped or a page's last pull request was
   last updated before the previous tag's commit. A commit's `change` is the number of the
   merged pull request whose `merge_commit_sha` is that commit, else `null`. **So a squash-
   or merge-committed repository maps every commit, and a rebase-merged one — or a commit
   pushed with no pull request — reports `null`.**

`changes` lists each distinct mapped pull request once, as a change object, in commit order;
the release pull request is among them. Answer: `{"schema_version", "repository", "tag",
"commit", "previous_tag", "previous_commit", "commits", "changes", "cost"}`.

**`change-checks`** — a pull request's final checks, from the head and merge time
`release-changes` reported, in one read plus one per selected run.

1. **The runs at `--head`** (`actions/runs?per_page=100&head_sha=<head>&event=pull_request`).
   Its runs are those whose `event` is `pull_request` (GitHub narrows the listing, and every
   run is checked again), created at or before `--merged-at` when given, so a post-merge
   `closed` run is excluded. Of those, only the latest-created run per `workflow_id` is kept,
   so a duplicate run at one head counts once. They are ordered by `workflow_name`. The pull
   request itself is not read.
2. **One read per selected run, its jobs** (`filter=latest`): each run carries `jobs`, the
   jobs of its latest attempt, so an earlier attempt's jobs never appear.

`--change` labels the answer and is not checked against GitHub. Answer: `{"schema_version",
"repository", "change", "runs", "cost"}`, where `change` is `{"number", "head_sha",
"merged_at"}` as given (`merged_at` `null` when not given) and each run is a run object plus
`jobs`. `runs: []` means GitHub holds no such run at that head; a run with `jobs: []` means
its job listing came back empty. A pull request whose head ran one workflow costs 2 requests.

**`commit-runs`** — the runs GitHub recorded at a commit, by event, in one read. The commit
is `--commit`, or `--tag` resolved through `git/ref/tags/<tag>` with each annotated tag
dereferenced through `git/tags/<sha>`, which costs the reads that resolution takes. **The
runs at the commit** (`actions/runs?per_page=100&head_sha=<commit>`): every run, filtered to
the `--event` values when any are given, ordered by `created_at`. Nothing is deduplicated and
nothing is attributed by a timing window. Answer: `{"schema_version", "repository",
"commit", "events", "runs", "cost"}`, where `events` is the `--event` values given, `[]` for
every event.

**`run-jobs`** — the jobs of a run's latest attempt
(`actions/runs/<id>/jobs?per_page=100&filter=latest`), in GitHub's order; the run object
itself is not read. Answer: `{"schema_version", "repository", "run_id", "jobs", "cost"}`. An
unknown run exits 1 as not found. A job still in progress is reported as GitHub reports it.

`HostQueryError::cost` is the accumulated cost of every request the query made, the
failing one included, and `QueryCost::default()` for a failure before any request; its
`Display` renders `reason` alone. The field and `#[non_exhaustive]` were added together,
a breaking change to `onevcs::host_query::HostQueryError`: a consumer that built one or
matched it exhaustively now reads `reason` and `cost` by name.

**`host schema --json`** prints `{"schema_version": 1, "release-changes", "change-checks",
"commit-runs", "run-jobs"}`, each the JSON Schema of that answer, generated from the Rust
definitions the way `boundary schema --json` is.

```rust
// onevcs::host_query — each a typed operation the matching `onevcs host` verb renders.
pub const HOST_QUERY_SCHEMA_VERSION: u32 = 1;
pub fn release_changes(request: &ReleaseChangesRequest) -> HostQueryResult<ReleaseChanges>;
pub fn change_checks(request: &ChangeChecksRequest) -> HostQueryResult<ChangeChecks>;
pub fn commit_runs(request: &CommitRunsRequest) -> HostQueryResult<CommitRuns>;
pub fn run_jobs(request: &RunJobsRequest) -> HostQueryResult<RunJobs>;
pub fn host_schema() -> serde_json::Value;
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostQueryError { pub reason: String, pub cost: QueryCost }
pub type HostQueryResult<T> = std::result::Result<T, HostQueryError>;
pub struct RepositorySlug; pub struct CommitSha; pub struct PositiveId; pub struct Timestamp;
pub enum CommitSelector { Commit(CommitSha), Tag(String) }
pub struct QueryCost { pub graphql_points: u32, pub rest_requests: u32, pub requests: Vec<String> }
```


## Amendment: a repository's `post-checkout` is observed at session open

Git defines and runs hooks; onevcs observes what git did. At the two checkouts that put
a session's worktree on its branch — the `worktree add` that opens a session on a run
root or a new pool slot, and the `checkout` that reuses a pooled slot — a repository's
`post-checkout` runs exactly once, by git. onevcs installs no hook, suppresses none, and
runs none. Where a relative `core.hooksPath` would resolve to nothing from the clone a
`worktree add` runs in, that one command is handed the absolute form of the same
directory, resolved against the new worktree, so git honours the repository's setting.

git exits with the hook's result once the checkout has completed, so a non-zero,
signalled or timed-out git command over a checkout that did complete is the hook's
failure and never fails the open or the slot checkout. One over a checkout that did not
complete is git's own error, and fails the open as before. The checkout that returns a
slot when a pooled session closes runs the same hook: the close completes when only the
hook failed over a completed checkout at the same commit, and it records no event.

Event kinds added: `worktree-provisioned`, `worktree-provision-failed`.

Both are in the `development` phase. `worktree-provisioned` (the hook exited 0) is
`progress`; `worktree-provision-failed` (any other ending) is `attention`. Exactly one
is emitted per checkout on those two paths for which git ran a `post-checkout`
hook, after the session's `session-opened`, and neither where it ran none, as git's own
trace2 stream for that command answers. A hook that only the incoming branch tracks may
be in the worktree afterwards and still not have run, and then neither kind is emitted.

The payload is one exported type, `onevcs::WorktreeProvision`, and every key is always
present:

| Key | Type | Meaning |
|---|---|---|
| `hook` | string | `"post-checkout"` |
| `trigger` | string (`onevcs::ProvisionTrigger`) | `"worktree-add"` or `"slot-checkout"` |
| `worktree` | string | Absolute path of the checked-out worktree |
| `exit_status` | integer or null | The exit status git's checkout command ended with, which git takes from the hook; `null` when the command ended without one |
| `signal` | integer or null | The signal that ended git's checkout command, or `null` |
| `timed_out` | boolean | True when the existing bound `ONEVCS_GIT_HOOK_TIMEOUT` ended that command |
| `duration_ms` | non-negative integer | That command's duration |
| `output` | string | That command's combined stdout and stderr, carrying the hook's, credentials redacted, trimmed to at most its last 4096 bytes (`onevcs::PROVISION_OUTPUT_BYTES`, the longest string a stream payload holds uncut) on a UTF-8 boundary |
| `output_truncated` | boolean | Whether `output` was cut |
| `rerun` | string | One shell command line, printed for a person and never run by onevcs, through which git runs the same hook with the same three arguments in that worktree |

A hook that ends itself with a signal does not end git: git reports it through its own
exit status, so `signal` stays `null` and `exit_status` holds what git exited with.

## Amendment: a host's answer about a change request that can still change is reused for two hours

### A host's answer about a change request that can still change is reused for two hours

A finished-branches pass — `retire_finished`, `onevcs retire-finished`, `onevcs sweep`'s
`finished-branches` family and the pass a `session close` runs — asked the host about every
branch whose change request was open, or closed without merging, on every run. Nothing a
pass can read locally says such a change request has not moved, so the verdict above was
never reusable for one; on a host with several drivers each asked the same questions of
the same host, and the allowance they share was spent on answers that had not changed.

**So what the host answered is kept, and every pass on this host takes it for up to two
hours while nothing here has changed.** The two answers are the ones the verdict above
names: whether the change request merged, and at which head and commit; and whether it is
open.

**What an answer is kept under.** The identity and the branch; the change request's URL
and its target; every copy of the branch with its place and tip, the origin's among them;
the digest of the stream records the derivation reads for the branch; and every session
record of the identity that names the branch, a retry chain's every link included. The
base's tip is not part of it: the base moving changes nothing the host would answer.

**When the host is asked again.**

- At once, when anything above differs: a new tip on any copy, a copy that appeared or
  went, a session opened, closed, retried or changed, a publication or republication
  recorded, or any other stream record of the branch.
- When the answer is two hours old or older, or was written at a time later than this
  read's own clock.
- When the record is missing, unreadable, of another format, or written by another
  `onevcs` version; and when any input of its key cannot be read on this pass.

**A change made on the host alone is therefore seen within two hours.** A change request
merged there while nothing here moved is found by the first pass after its answer
expires, recorded as a late merge, and its branch retired by that same pass.

**A read the host did not answer is never kept.** It is asked again on the next pass,
whichever driver runs it, and it decides `keep` / `unknown` with the read named — never
that the change request is closed, absent or merged.

**What is never asked again at all** is unchanged and is not this record's business: a
merge the host reported and this host recorded, a retired branch, and a verdict reused
under an equal key are answered from the records above for as long as they stand.

**Where answers are stored.** `$ONEVCS_HOME/host-answers/`, one JSON document per identity
and branch, named by a digest of the two, written whole to a temporary file and renamed
into place. Read by this crate alone; deleting the directory costs one read of the host
per branch. A pass removes the answer of a branch it retired and of a candidate no copy
holds. No registry, session-record or stream version moves.

```json
{"format": 1, "onevcs": "0.56.0",
 "key": {"identity": "github.com/acme/project", "branch": "feature/unfinished",
         "change": "https://github.com/acme/project/pull/7", "target": "main",
         "copies": [{"kind": "checkout", "location": "/home/me/src/project",
                     "tip": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c"}],
         "records": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
         "sessions": "0d6f2c7a9e5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5"},
 "heard_at": 1796729293,
 "answer": {"merged": {"answered": null}, "open": {"answered": "open"}}}
```

**The window can be shortened, never lengthened.** `ONEVCS_HOST_ANSWER_REUSE_SECONDS`
takes a whole number of seconds from `0` to `7200`; `0` asks the host on every pass, and
any other value is refused naming the variable. It is an operator's and a journey's knob,
like the other bounds.

**Each record under the state root is read once per process.** A process that runs the
pass for several identities one after another — the engine's idle sweep does — reads each
session record and each stream once, and again only where the file has changed since: it
is taken again whenever its device, inode, size, modification or status-change time
differs, and one written within two seconds of being read is not remembered at all. Every
identity's pass still classifies against the whole listing, so the exclusions a caller
names and the live holders a pass finds protect exactly what they protected. The listing
is made before an identity's exclusive turn is taken and nothing about it runs inside
one.

## Amendment: an operation reports the remote calls it made

A consumer that shares one provider allowance across many processes has to know what
each operation spent, and nothing an operation answered said so. **So an operation that
called its remote host records one `remote-calls` event saying how many calls it made, on
the envelope stream that operation already writes.** There is no in-process observer and
no new reader: the counts arrive where every other event of the operation does.

Event kinds added: `remote-calls`.

It is in the `review` phase and its significance is `progress`. The payload is one key:

| Key | Type | Meaning |
|---|---|---|
| `calls` | object of string to positive integer | How many calls were started, by label. A label with no call is absent, never `0` |

```json
{"calls": {"graphql": 3, "rest": 2}}
```

**A label is the host implementation's own word, and nothing else here gives it a
meaning.** Each `RemoteHost` implementation names the kinds of call it makes; a consumer
sums what it is given and keys on the label as an opaque string. The GitHub
implementation's labels are `rest`, `graphql` and `other`: a call to a REST route, a call
GitHub answers through its GraphQL API, and a call whose API the client does not fix by
its name. A second implementation supplies its own labels and changes neither the kind nor
the key. The testing providers call no remote host and record none.

**A count is of calls started, not of what the provider charged.** One call is one
request the implementation handed its provider's client. A retry is another call; each
page read by a request of its own is another; a call the provider refused, failed or did
not answer counts exactly as one it answered. A call that could not be started at all —
the client is not installed — is not one. No argument, credential or response is
recorded.

**Where it is recorded: on the stream the operation writes its other events to.**

- **Every operation that records events** — a publication, a session's close, a change
  request read or moved, a review read or a reply, a landing by branch, a release read —
  records one `remote-calls` as the last event it writes, however it ended: a refusal and
  a failure report what they spent. It counts every call the operation made, the ones
  before it opened a stream and the ones after it closed one included. Where an operation
  writes several streams the calls are reported once: on the stream open around the
  others, or, for a command that had closed every stream before its last call, on the
  last stream it closed. An operation that called nothing records none. One that records
  no event at all has no stream to report on: a command of that kind reports nothing, and
  a library call of that kind leaves its calls to be carried by the next event stream
  written on its thread.
- **A prepared invocation** — `publish_branch_in_operation`, `recover_in_operation`,
  `integrate_in_operation` — is such an operation, so its `remote-calls` is mirrored into
  the invocation like every other event and read through `OperationEvents`, as its last
  event.
- **A finished-branches pass** — `retire_finished`, `onevcs retire-finished`, `onevcs
  sweep`'s `finished-branches` family and the pass a `session close` runs — records one
  per identity it examined and made a call about, on the host's one stream for those
  passes: the stream token `finished-branches`, read with `EventStream` or `EventLines`
  like any session's. Each carries two labels beside the usual ones: `identity`, the
  identity the calls were about, and `pid`, the process that made them, as a decimal
  string. A pass that asked the host nothing about an identity records nothing for it.
  The event is written after that identity's exclusive turn is given back, never inside
  it, and the calls it reports are not reported again by the operation the pass ran
  inside.

**A consumer sums.** Several events may describe one piece of work — a pass over several
identities, a pass several processes ran, a session's publication and the pass its close
ran — and no event restates another's calls, so the total for any selection is the sum of
`calls` over the events selected, label by label. A consumer attributing a pass to itself
keeps the events whose `pid` is its own, read from where its cursor stood before the
pass.

The addition widens the exhaustive `EventKind` enum, so it is a pre-1.0 minor release
(`feat!`). A build that predates the kind reads a stream carrying it as it reads any kind
it has no word for.

## Whether a release adoption can ever complete is answered here

A plan that waits on another repository's release can be written so its wait never
ends — a hold with no target, or a target the producer never publishes. Every fact that
decides it is this crate's configuration — the
producer's resolved release targets and `default_target`, the adoption rungs, and the
consumer's publication policy — so the rules are stated once, here, and an engine or a
host asks this validation and restates none of them.

```rust
impl MergePolicy {
    /// `false` for `local-direct`; `true` for `change-open`, `change-auto`, `change-direct`.
    pub fn opens_change_request(&self) -> bool;
}

pub fn adoption_check(query: &AdoptionQuery) -> Result<AdoptionVerdict>;
pub struct AdoptionQuery { pub consumer: String, pub producer: String,
                           pub adoption: Option<Adoption>, pub consumes: Option<TargetName>,
                           pub consumer_policy: Option<MergePolicy> }
pub const ADOPTION_VERDICT_VERSION: u32 = 1;
pub struct AdoptionVerdict { pub schema_version: u32, pub consumer: String, pub producer: String,
                             pub adoption: Adoption, pub releasing: bool,
                             pub target: Option<TargetName>, pub state: AdoptionState,
                             pub refusals: Vec<AdoptionRefusal>, pub unanswered: Option<String> }
pub enum AdoptionState { Completes, NeverCompletes, Unanswered }
pub struct AdoptionRefusal { pub rule: AdoptionRule, pub reason: String }
pub enum AdoptionRule { PublishedNoTarget, ConsumesUndeclaredTarget, Uninstalled, DefaultTaken }

// `RulesCheck` gains one field, `pub release: ReleaseFacts`: the facts `rules check` prints.
pub struct ReleaseFacts { pub adoption: Option<ResolvedAdoption>,
                          pub targets: Vec<TargetName>, pub default_target: Option<TargetName>,
                          pub declaration: Option<DeclarationSource>,
                          pub opens_change_request: bool, pub findings: Vec<String> }
pub struct ResolvedAdoption { pub rung: Adoption, pub from: AdoptionSource }
pub enum AdoptionSource { Rule { index: usize, file: PathBuf }, Default { file: PathBuf }, BuiltIn }
```

`consumer` and `producer` are spelled as `release_targets` takes a repository: an
identity key, a registered alias, an origin URL, or a path. The query's three optional
fields are the consumer node's own statements, and each `None` falls to the
repository: `adoption` to the consumer repository's rung and then the global rung,
exactly as `adoption_for` resolves them; `consumes` to the producer's `default_target`;
`consumer_policy` to the consumer repository's resolved `publication`.

A producer **releases** when it is a different identity from the consumer and resolves
at least one target through the three layers `release_targets` resolves. Four rules,
each refusing by its id with a `reason` naming the consumer, the producer and what to
change:

- `published-no-target` — the effective rung is `published` behind a releasing
  producer, no `consumes` is named, and the producer resolves no `default_target`:
  nothing can ever release the hold.
- `consumes-undeclared-target` — the `consumes` names a target the producer does not
  resolve; the reason lists the targets it does resolve.
- `uninstalled` — the consumer's rule declares `installs` (below), the producer releases,
  and the target the wait resolves to (the `consumes`, else the producer's
  `default_target`) is an artifact that list does not name: no dispatch of the consumer
  ever runs it. The reason names the artifact and the producer's targets the consumer
  does install, to name as its `consumes`.
- `default-taken` — the effective rung is `published`, no `consumes` is named, the
  producer releases and its `default_target` resolves, and that target's artifact is in
  the `installs` of a rule that does not match the consumer: the default serves another
  repository's install and says nothing about what this consumer consumes. The reason
  names the artifact and asks for a `consumes` target. It applies whatever the
  consumer's own rule declares, and beside `uninstalled` where both hold.

The first applies only behind a releasing producer. The `consumes` rule applies
whenever a `consumes` is named, a producer that releases nothing included, because a
wait on a target nobody publishes is no less endless for it. With no `consumes` named, a
producer that is the consumer's own identity or resolves no target answers `completes`
with `releasing: false`. Refusals are listed in the order above.

**`installs`: what a consumer runs.** A rule of `$ONEVCS_HOME/releases.yml` (the
`repositories:` list) may carry an optional key beside its `match:`:

```yaml
version: 1
default:
  adoption: published
repositories:
  - match: {name: onepipeline}
    installs: [npm:onetaskgraph-cli, pypi:onejudge-cli]
```

Each entry is an artifact id in the `<registry>:<package>` form a producer's
`release-targets.toml` gives a target's `id`, held to that grammar where it is read. The
key declares that the repositories the rule matches run exactly those artifacts — a
dispatch of that consumer runs nothing it does not list, so `installs: []` runs nothing
and an absent key states nothing. The rule a repository's `installs` comes from is the
one that matches it first, as for every key; a later rule that also matches it is
neither its own nor another repository's. `ReleaseRule` does not change and the file's
`version` stays `1`; an older `onevcs` ignores the key. A file that declares no
`installs` gives every verdict it gave before the key existed.

A target's **artifact id** is the `id` its producer's own declaration gives it, where
that declared target is what resolved — declared, or overridden by this host under the
same name. A target only this host names has no id, and neither installs rule refuses a
wait on one: an id nobody stated cannot be compared. An `installs` entry that is not an
identifier answers `unanswered` from this check, as any release-targets file that does
not read does.

`onevcs release targets <repo> --json` adds an `installs` field, the list as declared,
when the rule that matches the repository declares one, and omits it otherwise; the
text rendering ends with an `installs:` line under the same condition.

**The consumer's publication policy decides no rule.** A consumer whose publication
opens no change request (`local-direct`) completes under either adoption and with or
without a `consumes`: the engine that runs the plan holds its publication unlanded on
its origin until the release exists and then lands it, so whether a change request
opens says nothing about whether the wait can end. The policy is still resolved where
the query states none, so a consumer whose rules file does not read answers
`unanswered`, and `rules check` still states whether it opens a change request.

**What cannot be read is `unanswered`, never a refusal.** A consumer or producer this
host has not registered, a release-targets file that does not read, a producer whose own
`release-targets.toml` this build cannot read, and a producer whose `default_target`
names no target it resolves each answer `unanswered` with the reason. `Err` is reserved
for nothing a configuration can cause. Which artifacts a consumer installs is this
crate's to read once a host declares it in `installs`; whether a repository is a host's
own is a fact this crate does not hold, so no rule here reads it.

`AdoptionVerdict` is declared once, in the crate, and its JSON form is its `Serialize`
— the `JsonSchema` derived beside it is that document's schema, and the journeys
validate every printed verdict against it. Schema version 1, every field always
present, in this order:

```json
{
  "schema_version": 1,
  "consumer": "github.com/acme-corp/app",
  "producer": "github.com/acme-corp/widgets",
  "adoption": "published",
  "releasing": true,
  "target": null,
  "state": "never-completes",
  "refusals": [{"rule": "published-no-target", "reason": "the consumer … "}],
  "unanswered": null
}
```

`consumer` and `producer` are identity keys, or the reference as given where it did not
resolve; `adoption` is the effective rung (`fast` where neither the node nor any
readable document names one); `target` is what the wait resolves to — the named
`consumes`, else the producer's `default_target`, where the producer releases and the
producer resolves it — and `null` otherwise; `state` is `completes`, `never-completes`
or `unanswered`; `refusals` is empty unless `never-completes`, and `unanswered` is
`null` unless `unanswered`.

**`rule` is an open set within version 1.** `uninstalled` and `default-taken` joined it
without a version bump, because no field moved and a host that declares no `installs`
never writes either — its verdicts are the documents version 1 always printed. So a
reader routes on `state`, and must accept a refusal whose `rule` it does not know rather
than refuse the verdict; the generated schema enumerates the ids this build writes, and
is not a promise that no later build of version 1 adds one.

The command line is its rendering:

```
onevcs release check-adoption <PRODUCER> --consumer <REPO> [--adoption fast|published] [--consumes <TARGET>] [--policy <MERGE_POLICY>] [--json]
```

It exits `0` for `completes`, `1` for `never-completes` and `3` for `unanswered`, and
`--json` prints the `AdoptionVerdict` document. The text rendering writes the verdict's
facts and each `refused:` line to stdout, and an unanswered verdict's reason to stderr
as `onevcs: unanswered: …`.

**`onevcs rules check <repo>` states the release facts.** After every line it printed
before, unchanged, it prints `release adoption: <rung> (from <rule N in FILE | the
default in FILE | the built-in default; no release-targets file>)`, `release targets:`,
`release default target:`, `release declaration:` and `opens a change request: yes|no
(from publication)`, and writes one `onevcs: release finding: …` line to stderr per
release configuration a release verb refuses when it is used — a `default_target` naming no target the
repository resolves, a `release-targets.toml` this build cannot read, a release-targets
file that does not read. A repository with any finding exits `1`, naming the count on
stderr; a sound one exits `0` as before. `ReleaseFacts` is that section as a value, and
`RulesCheck::release` carries it; its `adoption` is `None` exactly where the
release-targets file could not be read, which prints `release adoption: unknown`.

## Sessionless standing comments and artifact queries

This additive amendment is authoritative in `standing_comment.rs` and
`host_query.rs`; the generated host schema bundle is now version **2**. Existing
host answers and the new host answers retain `schema_version: 1`. The bundle's
version is independent of each answer's version. The v2 golden includes the three
new host answers and the standing comment request, comment and outcome schemas;
previous answer shapes remain unchanged.

```
onevcs change comment upsert <URL> --key KEY --body-file PATH [--head SHA] [--json]
onevcs change comment show <URL> --key KEY [--json]
onevcs host runs --repo OWNER/NAME --branch REF --workflow ID --event push --limit N [--json]
onevcs host run-artifacts --repo OWNER/NAME --run ID [--json]
onevcs host artifact --repo OWNER/NAME --id ID --output PATH [--json]
```

```rust
pub struct StandingCommentRequest {
    pub change: ChangeRef,
    pub key: String,
    pub body: String,
    pub expected_head: Option<String>,
}
pub struct StandingComment { pub id: CommentId, pub url: String, pub body: String }
pub enum StandingCommentStatus { Created, Updated, Unchanged, Stale }
pub struct StandingCommentOutcome {
    pub comment: Option<StandingComment>,
    pub status: StandingCommentStatus,
    pub diagnostic: Option<String>,
}
pub fn upsert_standing_comment(providers: &Providers<'_>, request: &StandingCommentRequest) -> Result<StandingCommentOutcome>;
pub fn read_standing_comment(providers: &Providers<'_>, change: &ChangeRef, key: &str) -> Result<Option<StandingComment>>;
```

A URL uses the same `ChangeRef::Url` resolution as review feedback, with
`Providers::real()` on a clean runner. No registry, session, checkout or Actions
variables are needed and no local state is created. Session references retain
existing session resolution. Keys contain 1–256 bytes and no control characters;
write bodies are nonblank, and an expected head is a full commit SHA. The GitHub
body limit is 65,536 characters including the appended marker. An owned comment
has both the authenticated author and the exact trailing marker
`<!-- onevcs:standing-comment:v1:<lowercase SHA-256 of UTF-8 key> -->`, separated
from its visible body by two newlines. The API strips this marker on reads.
Comments by other authors, unrelated comments and descriptions are preserved.
This sessionless verb performs **no public-output screening** and creates no
state, even on a host that has registry terms or phrase lists. Its body is the
caller's responsibility; it is not for posting text that may carry private terms.
The CI consumer builds its body from the repository's own budget results on its
own change request. This does not alter the registry-based boundary on other verbs.
Multiple owned matches are an error. Reads perform one paged read, without polling.

A matching body returns `Unchanged`. A mismatched expected head returns `Stale`
with a diagnostic and no write, even for an otherwise identical body. Statuses
serialize as `created`, `updated`, `unchanged`, `stale`; absent optional request
and outcome fields are omitted and deserialize as `None`. `show --json` prints
a comment or `null`; `upsert --json` prints the outcome. Without `--json`, show
prints the URL and visible body, or nothing when absent; upsert prints the lowercase
status and any stale diagnostic on stderr. GitHub heads must be full commit SHAs,
owned comment IDs must be nonblank marker-safe IDs, and their URLs must address
GitHub issue comments over HTTPS; malformed responses fail instead of reporting
stale or successful outcomes. Stale is an answered
outcome (exit 0); unsupported providers return `Error::NotImplemented` (CLI 70).
Other validation and host failures use the existing error mapping.

The provider has no transactional create-if-absent or head-and-write operation.
**The calling action must serialize creators per destination/key**, using its
concurrency group. A remote branch may move after the head check. This API does
not promise compare-and-swap, nor create a local lock or retry an ambiguous write.
`RemoteHost` adds default-unsupported `read_standing_comment(change: &ChangeId,
key: &str)` and `upsert_standing_comment(change: &ChangeId, key: &str, body: &str,
expected_head: Option<&str>)` methods with the same return types as above, so
existing implementors compile unchanged.

```rust
// onevcs::host_query
pub struct RunsRequest { pub repo: RepositorySlug, pub branch: String, pub workflow: PositiveId, pub event: String, pub limit: u32 }
pub struct RunArtifactsRequest { pub repo: RepositorySlug, pub run_id: PositiveId }
pub struct ArtifactRequest { pub repo: RepositorySlug, pub artifact_id: PositiveId, pub output: PathBuf }
pub struct HostRuns { pub schema_version: u32, pub repository: String, pub branch: String, pub runs: Vec<Run>, pub cost: QueryCost }
pub struct HostArtifact { pub id: String, pub name: String, pub size_bytes: u64, pub expired: bool }
pub struct HostArtifacts { pub schema_version: u32, pub repository: String, pub run_id: String, pub artifacts: Vec<HostArtifact>, pub cost: QueryCost }
pub struct ArtifactDownload { pub schema_version: u32, pub repository: String, pub artifact_id: String, pub path: String, pub cost: QueryCost }
pub fn runs(request: &RunsRequest) -> HostQueryResult<HostRuns>;
pub fn run_artifacts(request: &RunArtifactsRequest) -> HostQueryResult<HostArtifacts>;
pub fn artifact(request: &ArtifactRequest) -> HostQueryResult<ArtifactDownload>;
```

`runs` makes one request to the workflow's runs route, filtering exact branch,
workflow id, event and completed status both in the query and in returned facts.
`limit` is 1–100. It sorts the current response page newest first and does not
follow its next page or query historical commits. Each `Run` already carries
`head_branch`, `head_sha` and the latest `run_attempt`; no new run fields are added.
An empty result means no eligible run on that page. The consumer diagnoses an
unavailable baseline when that page has no usable artifact, and proves ancestry
with local git. It must not walk older runs through this API.

`run_artifacts` lists the named run's artifacts, following pagination and retaining
expiration facts. `artifact` downloads a ZIP archive to `output`; extraction and
provenance validation belong to the consumer. A failed request leaves an existing
output intact. Missing, expired and unauthorized archive reads fail with their
host diagnostic. The existing token precedence, error mapping and `QueryCost`
apply. Each archive GET counts one GitHub REST request, including the REST redirect;
the redirected object-store archive bytes are a separate transfer and do not count
as another GitHub REST request. No new HTTP client or installed host CLI is added.


## Amendment: the commit and artifact reads budget history needs

Budget history is only useful if a person can see which commit moved a number, when, by
whom, and open it — and find every saved result of a name without knowing a workflow id.
These reads answer that through `onevcs` alone, from the host or from a checkout, so no
consumer runs git or calls GitHub itself. Everything here is additive: no existing type
gains a field and no existing answer changes. The three answers carry `schema_version: 1`;
the schema bundle `host schema --json` prints moves to version **3**, adding `artifacts`,
`commits` and `merged-change`, and `tests/golden/host-schema-v3.json` is its checked-in
copy.

```
onevcs host artifacts --repo OWNER/NAME --name NAME [--after ID] [--if-changed-from REVISION] [--max-pages N] [--json]
onevcs host commits --repo OWNER/NAME --branch REF [--after SHA] [--since TIMESTAMP] [--max-pages N] [--json]
onevcs host merged-change --repo OWNER/NAME --commit SHA [--json]
```

```rust
// onevcs::host_query — no registry, no state root, every request counted in `cost`.
pub struct NamedArtifactsRequest { pub repo: RepositorySlug, pub name: String, pub after: Option<PositiveId>, pub if_changed_from: Option<String>, pub max_pages: u32 }
pub struct NamedArtifact {
    pub id: String, pub size_bytes: u64, pub expired: bool,
    pub created_at: Timestamp, pub expires_at: Option<Timestamp>,
    pub run_id: String, pub run_attempt: Option<u64>,
    pub head_branch: Option<String>, pub head_sha: CommitSha,
    pub same_repository: bool,          // false when the run's head is a fork's
}
pub struct NamedArtifacts { pub schema_version: u32, pub repository: String, pub name: String, pub artifacts: Vec<NamedArtifact>, pub complete: bool,
    pub revision: Option<String>, pub newest_page_unchanged: bool, pub charged: u32, pub cost: QueryCost }
pub fn named_artifacts(request: &NamedArtifactsRequest) -> HostQueryResult<NamedArtifacts>;

pub struct CommitsRequest { pub repo: RepositorySlug, pub branch: String, pub after: Option<CommitSha>, pub since: Option<Timestamp>, pub max_pages: u32 }
pub struct CommitFacts { pub sha: CommitSha, pub parents: Vec<CommitSha>, pub summary: String, pub author: String, pub committed_at: Timestamp, pub url: Option<String> }
pub struct HostCommits { pub schema_version: u32, pub repository: String, pub branch: String, pub commits: Vec<CommitFacts>, pub complete: bool, pub cost: QueryCost }
pub fn commits(request: &CommitsRequest) -> HostQueryResult<HostCommits>;

pub struct MergedChangeRequest { pub repo: RepositorySlug, pub commit: CommitSha }
pub struct MergedChange { pub schema_version: u32, pub repository: String, pub commit: CommitSha, pub change: Option<Change>, pub cost: QueryCost }
pub fn merged_change(request: &MergedChangeRequest) -> HostQueryResult<MergedChange>;

// onevcs::history — the same facts for a local checkout, with no host request.
pub fn commit_facts(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<CommitFacts>>;
```

The five answer structs — `NamedArtifact`, `NamedArtifacts`, `CommitFacts`, `HostCommits`
and `MergedChange` — are `#[non_exhaustive]`, so a later field is not a break; the three
requests are not, because a consumer builds them. Everything the section on read-only host
queries says of the common output, the state root, authentication, the `gh` seam, cost, a
failure's object and exit status holds for these three as well.

- **`artifacts`** reads `actions/artifacts?name=<name>&per_page=100`, newest first as
  GitHub lists them, and keeps only artifacts whose name is exactly `--name`. Each carries
  the run that uploaded it, from the listing's `workflow_run`: `run_id`, `head_branch`
  (`null` where GitHub reports none), `head_sha`, and `same_repository`, which is whether
  the run's `repository_id` and `head_repository_id` are one id — so a fork whose branch is
  also called `main` is told apart. `run_attempt` is `null` where the listing does not say,
  which GitHub's does not. An expired artifact stays listed with `expired: true`.
- **`commits`** reads `commits?sha=<branch>&per_page=100`, with `&since=<timestamp>` when
  `--since` is given, newest first as GitHub lists them. A commit's `summary` is its subject
  as git's `%s` spells it, `author` is the git author's display name — never an e-mail
  address, nor the GitHub account — `committed_at` is the committer's date, and `url` is
  its page on the host (`null` where GitHub gives none).
- **`merged-change`** reads `commits/<sha>/pulls?per_page=100` and answers the merged pull
  request whose `merge_commit_sha` is the commit, as a change object, and `null` where
  there is none. A pull request that merely contains the commit — its head, an open one's
  test merge, one squashed into another commit — is not it.
- **`after` stops a listing early.** Given `--after`, a listing stops at the first page
  holding that artifact id or commit and leaves out it and everything older, so asking again
  for a repository where nothing is new costs one request. An id the listing never reaches
  leaves the listing read to its end or its bound.
- **A revision makes the repeat free, and vouches for the newest page only.** `revision` is
  the listing's newest (first) page's `ETag`,
  opaque to the caller and `null` where the host gave none. Asked with `--if-changed-from`
  carrying the `revision` an earlier answer gave for the same question, the first page is
  asked conditionally (`If-None-Match`); GitHub answers 304 and does not charge for it, and
  the answer is `newest_page_unchanged: true` with `artifacts: []`, `charged: 0`, `complete: true` — no
  bound ended a walk, since there was nothing to walk — and as its `revision` the one it was
  asked with, byte for byte: GitHub's 304 names the same `ETag` in its strong spelling. A revision that is
  not printable ASCII of at most 200 bytes is refused before any request. That 304 says
  only that no artifact was added to or removed from the newest page, where every new
  artifact appears; older pages are not asked again, so a change confined to them (an
  artifact expiring, say) goes unseen, and a caller that needs those lists again without
  the revision. *(The plan's contract block named this field `unchanged`; it is
  `newest_page_unchanged` by the manager's ruling, since `unchanged` claimed the whole
  listing, which one conditional request does not verify.)*
- **Sent and charged are two counts.** `cost` keeps its meaning — every request sent,
  charged or not — so a repeat whose newest page is unchanged is one request in `cost` and 0 in
  `charged`.
  `charged` counts the responses the host's allowance was charged for: every one but a 304.
- **`complete` is false only when `--max-pages` ended the walk first.** The bound is at
  least 1 (`0` is refused before any request) and is 10 pages, a thousand items, where the
  command line does not name one. A page that failed is never a shorter list: it is an
  exit 1 whose failure object carries every request made, the failing one included.

`history::commit_facts` answers `history::log`'s commits — the same range, order and
`first_parent` reading — as `CommitFacts`: parents and subject read off the commit object
as `log` reads them, `author` the author's name without the address beside it, and
`committed_at` the committer's time in UTC as GitHub writes one. `url` is the commit's page
on the host the repository's `origin` names, spelled from the origin URL with no request,
and `None` where the origin names no host `onevcs` knows (only GitHub today) or there is no
origin. A SHA-256 repository's commits are refused, since `CommitSha` names a SHA-1 commit.
Whether a clone is shallow, ancestry and how many commits lie between two are
`is_shallow`, `is_ancestor` and the length of `log`'s answer.

Every answer's keys, in the order an answer writes them, with the fields that may be `null`
— held to the generated schema by
`tests/contract.rs::the_history_reads_amendment_names_the_fields_the_schema_carries`:

```json
{
  "artifacts": ["schema_version", "repository", "name", "artifacts", "complete", "revision", "newest_page_unchanged", "charged", "cost"],
  "artifact": ["id", "size_bytes", "expired", "created_at", "expires_at", "run_id", "run_attempt", "head_branch", "head_sha", "same_repository"],
  "commits": ["schema_version", "repository", "branch", "commits", "complete", "cost"],
  "commit-facts": ["sha", "parents", "summary", "author", "committed_at", "url"],
  "merged-change": ["schema_version", "repository", "commit", "change", "cost"],
  "nullable": {
    "artifacts": ["revision"],
    "artifact": ["expires_at", "run_attempt", "head_branch"],
    "commit-facts": ["url"],
    "merged-change": ["change"]
  }
}
```

## Amendment: sealed session placement and explicit tree release

A session can keep its clone and worktree under a caller-owned absolute directory.
The caller decides whether its content may cross into shared space; onevcs applies no
content policy. Shared placement remains the default and behaves as before.

```rust
pub enum Placement {
    Shared,
    Sealed { root: PathBuf },
}
// SessionRequest gains these serde-default fields, omitted when Shared / None:
//   pub placement: Placement
//   pub resume_bundle: Option<PathBuf>
// Session gains a serde-default field, omitted when None:
//   pub sealed_bundle: Option<PathBuf>
pub struct Candidate { pub tree: String, pub base: String }
pub struct ReleaseMessage { pub subject: String, pub body: Option<String> }
pub struct Released { pub branch: String, pub commit: String, pub tree: String }
// Vcs gains these methods; Git implements them. Other providers default to refusal.
fn prepare_release(&self, token: &SessionToken) -> Result<Candidate>;
fn release_session(&self, token: &SessionToken, tree: &str, message: &ReleaseMessage) -> Result<Released>;
// Public CLI argument additions mirror these flags:
//   SessionOpenArgs  pub sealed_root: Option<PathBuf>
//   SessionOpenArgs  pub from_bundle: Option<PathBuf>
pub struct SessionReleaseArgs { pub token: String, pub tree: String, pub subject: String, pub body: Option<String> }
// The library entry points use Providers exactly as close_session does:
pub fn prepare_release(providers: &Providers<'_>, token: &SessionToken) -> Result<Candidate>;
pub fn release_session(providers: &Providers<'_>, token: &SessionToken, tree: &str, message: &ReleaseMessage) -> Result<Released>;
```

`Placement` serializes as a `kind`-tagged, kebab-case enum. `ReleaseMessage.body`
is omitted when absent. A root must be absolute. A sealed run lives at
`<root>/onevcs/<identity-dir>/<token>/`, with `clone/` and `worktree/` beneath it,
never under `$ONEVCS_HOME/workspaces` or in a pool slot. Its session record says
`sealed: true`. Sealed placement does not reuse a shared `worktree_of` directory.
`resume_bundle` is a bundle path, valid only with sealed placement; its single
branch is continued rather than cut fresh. An explicit branch must agree with it.

```
onevcs session prepare-release TOKEN
onevcs session release TOKEN --tree ID --subject SUBJECT [--body BODY]
```

`prepare_release` refuses shared sessions. It commits tracked and untracked work,
leaving gitignored files out, inside the sealed clone, and prints exactly
`{"tree":"<tree id>","base":"<base commit id>"}` as JSON. The base is the commit
the session opened against, fixed for its lifetime. Preparing again without new
work returns the same candidate tree. A caller screens that complete tree.

`release_session` refuses shared sessions and commits pending work in the same way.
If the current tip's tree differs from the supplied tree it refuses with
`candidate-changed`, transfers nothing and leaves the session unreleased. Otherwise
it creates one new commit with only the session base as parent, the supplied tree,
and the given subject and optional body. Only that commit's reachable objects cross
into the execution checkout, under the session branch: intermediate commits,
messages and trees of the sealed clone never cross. Its JSON result is `Released`.
The subject must be one nonempty line and the message must contain no NUL. A second
release of an already released session is refused.

Publishing, preserving or describing an unreleased sealed session refuses with
`not-released` before touching any remote. After release, publication and close
behave as for a shared session on the released branch. Closing a released sealed
session also removes its original clone and worktree beneath the sealed root.

Closing an unreleased sealed session never hands its branch back. It commits
pending tracked and untracked work behind the incomplete-step marker, leaving
ignored files out, writes the branch and its history as
`<root>/onevcs/bundles/<flattened branch>.bundle` (slashes become hyphens), returns
that path in `Session.sealed_bundle`, and removes the entire run root. The caller
owns bundle encryption. A later sealed open with `resume_bundle` and the same branch
continues that history. Sweep and reclaim never read or delete under a sealed root.

Sealed session records write schema version 4. Shared sessions keep writing version 3
unchanged, and this build reads both. Older readers refusing sealed v4 records fail
closed rather than treating an unreleased sealed branch as shared.
The optional internal keys `sealed_root`, `sealed_base`, `released_commit` and
`sealed_bundle` are omitted when absent. The sealed v4 golden holds
the new shape to its writer; the existing shared v3 goldens stay unchanged.

### Any local repository's history is read, and a throwaway checkout of it opened, with no onevcs setup

A consumer testing against real commits — `llmlint-test-package` is the first — needs
to read a repository's history and build a faithful copy of a past state on its own
machine, without registering the repository, without any `ONEVCS_HOME` state, and
without risk to the checkout it is working in. These are general git reads, so they
live here rather than in each consumer as its own plumbing. The surface is a public
module, `history`, and nothing else; it has no command, because no command renders it.

```rust
pub mod history {
    /// One commit as the repository holds it.
    pub struct Commit {
        pub id: Sha,            // the full commit id
        pub parents: Vec<Sha>,  // in order; empty for a root commit, two or more for a merge
        pub summary: String,    // the subject line
    }

    /// One path's change between two trees, with git's default rename detection.
    pub enum Change {
        Added { path: PathBuf },
        Deleted { path: PathBuf },
        Modified { path: PathBuf },
        Renamed { from: PathBuf, to: PathBuf },  // modified or not
        TypeChanged { path: PathBuf },           // e.g. a file became a symlink
    }

    /// Resolve any revision (`HEAD`, a branch, a full or abbreviated id) in `repo`.
    /// `Ok(None)` when it names no commit present in this repository (an id that was
    /// rewritten away, or one a shallow clone never fetched); `Err` only for a fault
    /// such as `repo` not being a git repository.
    pub fn commit(repo: &Path, rev: &str) -> Result<Option<Commit>>;

    /// Whether `ancestor` is reachable from `descendant` (a commit is its own ancestor).
    pub fn is_ancestor(repo: &Path, ancestor: &Sha, descendant: &Sha) -> Result<bool>;

    /// Whether `repo` is a shallow clone, so history it lacks may simply be unfetched.
    pub fn is_shallow(repo: &Path) -> Result<bool>;

    /// Changes from `from`'s tree to `to`'s tree; `from: None` means the empty tree.
    /// Paths are repository-relative, with `/` separators on every platform.
    /// Names the paths `patch` does.
    pub fn changes(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<Change>>;

    /// The unified diff from `from`'s tree to `to`'s tree; `from: None` means the empty tree.
    /// Names the paths `changes` does.
    pub fn patch(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<u8>>;

    /// The commits reachable from `to` and not from `from` (`from..to`; `None` means all
    /// of `to`'s history), newest first, following only first parents when `first_parent`.
    pub fn log(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<Commit>>;

    /// A throwaway checkout, in a new temporary directory outside `repo`. It shares
    /// `repo`'s objects without writing to `repo`: opening, using and closing one changes
    /// none of `repo`'s refs, config, index, working tree, worktree list, stash or objects.
    pub struct Snapshot { /* private */ }
    impl Snapshot {
        /// `Some(at)`: HEAD is `at`, detached, with index and working tree matching it.
        /// `None`: an empty base. HEAD is unborn, and the index and working tree are empty;
        /// the first `record` then makes a commit with no parent.
        pub fn open(repo: &Path, at: Option<&Sha>) -> Result<Snapshot>;
        /// The working tree's root.
        pub fn path(&self) -> &Path;
        /// Record the working tree as it stands, additions and deletions included, as a
        /// new commit on the snapshot's HEAD (a parentless one on an unborn HEAD). It
        /// exists only inside the snapshot.
        pub fn record(&mut self, message: &str) -> Result<Sha>;
        /// Make each path match `source`'s tree in both the working tree and the index:
        /// written and staged as there, symlinks kept as symlinks, and deleted from both
        /// where `source` lacks it. Staged, not recorded: an added path is in the index,
        /// so an ordinary `git diff HEAD` (or `git diff --cached` on an unborn HEAD) run
        /// in the snapshot reports its whole patch, and a rename is detectable.
        pub fn restore_paths(&mut self, source: &Sha, paths: &[PathBuf]) -> Result<()>;
        /// Remove the snapshot's directory. Dropping a Snapshot removes it too.
        pub fn close(self) -> Result<()>;
    }

    /// The root of the working tree holding `start`: `start` itself or its nearest
    /// ancestor that is a git working tree (a repository's, a linked worktree's or a
    /// submodule's), as an absolute path as git reports it. `Ok(None)` when `start`
    /// is inside none.
    pub fn worktree_root(start: &Path) -> Result<Option<PathBuf>>;

    /// One entry of a working tree that git does not ignore.
    pub struct WorktreeFile {
        pub path: PathBuf,          // relative to the root, `/`-separated as git spells it
        pub kind: WorktreeFileKind,
    }
    pub enum WorktreeFileKind { File, Symlink }  // a symlink is never followed, a symlinked directory included

    /// Every file and symlink in `repo`'s working tree that git does not ignore,
    /// tracked or untracked, sorted by path. A tracked path deleted from the working
    /// tree is absent; nothing under `.git` and nothing inside a nested repository is listed.
    pub fn worktree_files(repo: &Path) -> Result<Vec<WorktreeFile>>;

    /// The advice, in words a person acts on, that brings the missing history into
    /// a shallow clone (the git commands that deepen or unshallow it). `Ok(None)`
    /// when `repo` is not shallow.
    pub fn shallow_remedy(repo: &Path) -> Result<Option<String>>;

    /// A change request's number on the host of `repo`'s `origin` remote
    /// (on GitHub, a pull request's number). Serialized as the number.
    pub struct ChangeNumber(pub NonZeroU64);

    /// The head of change request `change` as `repo` already holds it, read with no
    /// network access. `Ok(None)` when `repo` holds no copy of it.
    pub fn change_head(repo: &Path, change: ChangeNumber) -> Result<Option<Sha>>;

    /// Make each change request's history available in `repo`, from its `origin`:
    /// its current head on the host and every commit that head reaches, kept so a
    /// later `change_head` answers it with no network. Writes only objects, and refs
    /// in a namespace onevcs owns and documents here; never a branch, a
    /// remote-tracking ref, a tag, HEAD, the index, the working tree or config.
    /// One answer per requested change, in order; a change the host cannot provide
    /// never stops the others.
    pub fn fetch_changes(repo: &Path, changes: &[ChangeNumber]) -> Result<Vec<FetchedChange>>;

    pub struct FetchedChange { pub change: ChangeNumber, pub outcome: ChangeFetch }

    #[non_exhaustive]
    pub enum ChangeFetch {
        Available { head: Sha },
        NoOrigin,                              // `repo` has no `origin` remote
        UnsupportedHost { identity: String },  // origin's normalized identity, on a host this build cannot fetch change requests from
        NotOnHost,                             // the host has no change request of that number
        Denied { detail: String },             // the host refused access with the credentials git used
        Unreachable { detail: String },        // the host could not be reached
    }
}
```

`Sha` and `Result` are the crate's existing types. Four things about how this holds:

- **Nothing in it reads or writes the state root.** Every git command here runs as asked
  and nothing more — none of the memo, proofs, checkout turns or in-process answers the
  registered-repository reads go through, each of which is keyed to or recorded under
  `ONEVCS_HOME` — and a caller's own `GIT_DIR` and its kin are dropped, so the
  repository asked is the one `repo` names.
- **A commit is the commit object, not the graph a shallow clone or a replacement ref
  shows.** `parents` are read off the object, so a shallow clone's oldest fetched commit
  still names the parent the clone lacks, and replacement refs are not applied. A
  caller's id that is not 4 to 64 hexadecimal digits is refused as `Invalid` rather
  than handed to git, where it could read as an option or an expression.
- **A snapshot is a repository of its own, borrowing `repo`'s object store through git's
  alternates file** — never a worktree of `repo`, which would write `repo`'s worktree
  list. Every object it writes lands in its own store. Its local configuration fixes
  what a host's global configuration would otherwise vary: no line-ending conversion
  (`core.autocrlf=false`), symlinks written where this process can make them, no hooks,
  no signing. A recorded commit is made by plumbing under a
  fixed identity, so a host with no git identity configured can record one. A shallow
  `repo`'s boundary is copied in, so history in the snapshot reads as it does in `repo`.
- **A restored path is replaced whole.** What stands at the path is removed from index
  and working tree first and the source's entry checked out over it, so a directory is
  left holding exactly what the source's holds and a path the source lacks is gone
  from both. A path below a symlink is inside nothing, so the link is never followed
  to remove what it points at.

`patch` is additive beside `changes`. It compares the same trees with the same rename
detection and refuses a missing revision the same way, and the two name the same paths.
Neither answers to an attribute, to `diff.renameLimit` (both find renames under git's
default limit of 1000 files) or to a submodule configured to be ignored. Three things about
how it holds:

- **The bytes are git's own and nothing on the host moves them.** They carry `a/` and `b/`
  prefixes, no colour and full object ids. No git configuration (the system's, the
  person's or the repository's), external diff, text conversion or attribute applies, a
  committed `.gitattributes` included.
- **A binary file is named as differing, without its content**, so a patch holding one
  does not apply. What is binary is git's reading of the content. Two equal trees give no
  bytes.
- **It writes nothing in `repo` and contacts no host.** The diff runs in a temporary bare
  repository borrowing `repo`'s objects, so an object a partial clone lacks is an `Err`
  rather than a fetch.

The working-tree reads and the change-request history beside them are additive: no
existing item or answer changes. Seven things about how they hold:

- **A working tree is the one git reports.** `worktree_root` resolves symlinks in
  `start` first and asks git for the top level of the directory it names (its parent,
  where it names a file), so a linked worktree and a submodule answer their own root and
  a symlinked path answers the root it leads to. A path that does not exist is refused
  as `Invalid`; a bare repository or a `.git` directory is inside no working tree.
- **`worktree_files` is git's own listing, never a second matcher.** It is the tracked
  and the untracked-but-not-ignored paths git lists, every ignore source git reads
  applying (nested `.gitignore` files, `.git/info/exclude`, `core.excludesFile`), each
  read off the working tree without following a link. A tracked path that is gone is
  absent, and so is one below a directory a link now stands in place of, which git's
  own `--deleted` listing follows the link into and misses. A symlink is `Symlink`
  whatever it points at, a directory standing
  where git lists a path (a submodule's gitlink, an untracked nested repository) is
  not listed, and nothing is written — the index included. `repo` may be any directory
  inside the working tree; the whole tree is listed, relative to its root.
- **The ref namespace is `refs/onevcs/changes/<N>/head`.** `fetch_changes` writes
  change request `N`'s head there, forced, so a head force-pushed on the host replaces
  the copy; `change_head` reads exactly that ref and asks no host. The refs keep every
  commit they reach from garbage collection. A head is always a commit: where the host's
  ref names an annotated tag, the commit it tags is the head, and where it names no
  commit the call is an `Err` once every other change has been answered, and no ref is
  kept for that change. The fetch writes no tag, no `FETCH_HEAD`,
  moves no remote-tracking ref however `origin`'s refspecs are configured
  (`--refmap=`), prunes nothing, fetches no submodule and runs no housekeeping. It is
  the one write this module makes into the repository it is pointed at, and like
  every read here it reads nothing under `ONEVCS_HOME`.
- **A shallow clone gets the commits below its boundary too, and stays shallow.** The
  fetch claims nothing to the host that would hide what the clone lacks, so every commit
  the head reaches, with its files, is held in `repo`; `.git/shallow` is not written.
  Each held parent of a boundary commit is kept from garbage collection by
  `refs/onevcs/changes/ancestors/<commit>`, in the same namespace. `commit` and
  `Snapshot::open` read those commits by id.
- **GitHub is the one host it fetches change requests from**, by the ref GitHub keeps
  for a pull request's head, `refs/pull/<N>/head`. The host is decided from `origin`'s
  URL as configured and as git rewrites it (`url.<base>.insteadOf`): where either is a
  `github.com/OWNER/NAME` repository in any spelling, it is GitHub's. Any other origin
  answers `UnsupportedHost`, whose `identity` is the rewritten URL normalized as
  `checkout_state` normalizes it. No caller names a host's ref, this namespace or the
  classification below.
- **What the host advertises decides `NotOnHost`.** The heads asked for are listed
  first (`ls-remote`), and a number the host lists no head for is `NotOnHost` while
  the others are fetched in one fetch; where that fetch fails, each change request is
  fetched on its own and answered for itself, so one the host stopped serving since it
  was listed stops none of the others.
- **A failure is classified from git's own words, refusal first.** Git is run untranslated
  (`LC_ALL=C`) wherever its words decide the answer, whatever the host's locale. It follows a
  refusal with the same "Could not read from remote repository" it prints for a host
  it never reached, so a refusal is asked first: authentication failed, a repository
  the host hides ("Repository not found", or an HTTP 401, 403 or 404), a public key
  refused, or no credential to offer with prompts disabled is `Denied` — never
  `NotOnHost`, since the host's hiding a repository says nothing about its change
  requests. A host that could not be resolved, connected to, or that answered an HTTP
  5xx, or a local stand-in that is not there, is `Unreachable`. `detail` is git's
  message with credential-shaped values redacted. A refusal of the listing is every
  requested change's answer. A failure that is none of these, `repo` not being a
  repository, and an `origin` whose URL is blank are an `Err`.

`shallow_remedy` answers `None` exactly where `is_shallow` answers `false`, and
otherwise names `git fetch --deepen=<N>` and `git fetch --unshallow`, to be run in
`repo`.

### A file in a worktree is linked to the GitHub page showing exactly its bytes, or says why it cannot be

A person judging a worker's output needs the instructions it followed, and a worker is
handed a repository's file — a `SKILL.md` — at a commit that keeps moving. A permalink to
the exact bytes keeps that evidence readable for as long as the host keeps the commit. The
engine asks for one per file it hands a worker, at dispatch, and records the serialized
answer in its journal, so the field names, the `state` tag and the reason words below are
part of the contract. It is a library function with no command, because nothing but a
linking consumer asks it.

```rust
pub fn file_link(worktree: &Path, file: &Path) -> FileLink;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum FileLink {
    /// A web page that shows exactly the bytes `file` held when it was asked.
    Linked {
        url: String,    // https://github.com/<owner>/<name>/blob/<commit>/<path>, each path segment percent-encoded
        commit: String, // 40 lowercase hex characters
        path: String,   // repository-relative, `/`-separated, symlinks resolved to the real file
    },
    /// No such page exists, and why.
    Unlinked {
        reason: UnlinkedReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>, // as above, where onevcs got far enough to know it
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnlinkedReason {
    OutsideRepository, // the file, symlinks resolved, is not inside the worktree's repository
    NoWebHost,         // the worktree's identity is a local path, or a host onevcs builds no web link for
    NotOnHost,         // no commit the GitHub origin carries holds these bytes at this path
    Unreadable,        // the file, or git, could not be read
    Invalid,           // `web_link`'s alone (its amendment below): a malformed value, which `file_link` never answers
}
```

```json
{"state": "linked", "url": "https://github.com/acme-corp/hosted/blob/<commit>/docs/with%20space.md", "commit": "<commit>", "path": "docs/with space.md"}
{"state": "unlinked", "reason": "not-on-host", "path": ".agents/skills/review/SKILL.md"}
{"state": "unlinked", "reason": "outside-repository"}
{"state": "unlinked", "reason": "no-web-host", "path": "README.md"}
{"state": "unlinked", "reason": "unreadable"}
```

The rule, which is all of what decides an answer:

- **The identity is the one onevcs resolves for its own sessions.** A session's worktree
  is resolved through its session record, so the worktree of a per-run clone whose
  `origin` is a local execution checkout has the GitHub identity that clone was made
  for. Any other repository resolves as a registered checkout, or by its `origin`: a
  hosted URL is the identity, and a local path is followed to the repository it names.
  `no-web-host` is only an identity that is itself a local path, or a host other than
  `github.com`.
- **The commit is the newest in HEAD's first-parent history, HEAD included, that the
  GitHub origin carries** — and it is linked only where its blob at the file's
  repository-relative path, a regular file, is byte-identical to the file as read now;
  otherwise the answer is `not-on-host`. So a branch with unpushed commits still links
  its newest pushed ancestor wherever the file is unchanged since it, and an uncommitted
  or unpushed edit is never linked.
- **"Carries" is proven from refs fetched from the GitHub origin, never from a ref only a
  local checkout holds.** The proof is the `refs/remotes/origin/*` of the repository whose
  own `origin` is the identity's: for a session, the execution checkout its record
  names, whose objects the session's clone borrows. A session clone's own remote-tracking refs begin as its lender's
  local branches, so they prove nothing and are never read as proof.
- **Symlinks are resolved first.** The file's path is its real path inside the
  repository, so a file reached through a linked directory (`.claude/skills ->
  ../.agents/skills`) links the real file, never a symlink's page; a symlink that leaves
  the repository is `outside-repository`.
- **No host call, and no error.** The proof is the fetched refs, so nothing is fetched
  and no GitHub API call is made, which costs no REST quota. Every failure — a missing or
  unreadable file, a git read that fails, a state root that cannot be read — is an
  `Unlinked` reason, because the caller is a dispatch that must neither fail nor wait on
  a link.

### Preservation and publication upload one screened commit, and a merged delivery is read by its exact head and base

A branch is a reference its worker may move at any moment, so a verb that screened the
branch's tip and then pushed the branch *by name* uploaded whatever the branch pointed at
by the push — content no boundary check read. `preserve`, a stack base's push and every
publication path (`publish`, `publish_with_cancellation`, `publish-branch`, `recover`,
and the re-push after a moved base) now resolve **one immutable commit**, hold exactly
that commit's outgoing content to the public boundary, push exactly that commit onto the
branch's name **without force**, and report exactly that commit: `Preserved::commit`, the
`push` event's tip, the change request's head and the merge all name it. A commit made to
the branch after the screen is left on the branch, unpushed. A non-fast-forward is
refused as it always was, so newer work on the origin is never overwritten. The one
publication that is not forward is unchanged too: a stacked branch replayed onto the root
is no descendant of the host's copy, so it replaces exactly the one commit this
repository last saw there, under a lease (`--force-with-lease`), and is refused if the
origin moved past it. `preserve`
keeps everything else it was — its `--no-verify` exception, its no-op on an unchanged
head, `no-remote`, and no change request and no base movement.

A merge a publication asks for is **conditional on that head**: `RemoteHost::merge`
merges [`ChangeRequest::head_sha`] and no other head, which `GitHub` asks with `gh pr merge
--match-head-commit <head>`, so a branch moved on the host after its last read is
refused by the host rather than merged. A head the host moved to that a publication then
adopts is held to the boundary before it is merged.

`PublicationCancellation::is_cancelled` is asked immediately before each effect a
publication makes on the host — its push, the opening of a change request, and the
merge — and a cancelled publication makes none of them. The engine decides when to cancel;
`onevcs` owns which effects a cancellation stops. Nothing already done is undone.

Before a publication opens a change request it looks for the open ones from its head,
**whatever their base** (`RemoteHost::find_open_changes_from`, recorded from onevcs#790). It
reuses exactly one, moving it with `retarget_change` onto the base it resolved where its base
differs. It refuses several, naming each, and refuses where the host refuses that move; in
neither case does it open another. `change show` and `change describe` find a session's change
by the same rule and move nothing. A host that answers the lookup `NotImplemented`, its
default, is asked `find_changes` for the resolved base, which is unchanged and open-only. A
landing this host recorded for the branch's change request is reconciled from the host's
`merged_head` as before. A
branch whose content the base already carries is `NothingToPublish`, whether the delivery
left its branch on the origin or deleted it.

`RemoteHost` gains `find_open_changes_from` for that lookup, each answer carrying the base the
host reports, and `find_merged_changes` for the one case none of it resolves — a branch
merged, deleted from the origin, and with no change request URL recorded anywhere:

```rust
pub trait RemoteHost {                                 // beside find_changes:
    fn find_merged_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>>;  // default: NotImplemented
    fn find_open_changes_from(&self, head: &str) -> Result<Vec<ChangeRequest>>;           // default: NotImplemented
}
```

`find_merged_changes` answers **every merged change request** from exactly `head` into exactly `base`,
however many pages the host's answer takes, each with the head the host reports merging
(`head_sha`), which `merged_head` / `merged_at` verify. An empty answer means the host
answered completely and holds no such merge. A refusal — `NotImplemented` from a host
written before it, or a read that failed — is a question nobody answered, and is never
read as "not merged". `GitHub` answers it from the REST listing with `state=closed`,
page after page until a short page, keeping the entries GitHub reports merged.
`find_changes` keeps its open-only answer, and no publication asks this read: it encodes
no workflow, and a caller decides when a delivery has nothing else to be resolved by.

Event kinds added: none.

## Amendment: the usage record, and the local store it is kept in

Every tool of the stack that calls GitHub writes one record per request, and a report
adds them up, so the record has one source: `crates/onevcs-usage`, a published crate of
its own that depends on `serde`, `serde_json`, `time`, `flate2` and nothing of onevcs's.
Records stay on the machine, or in the CI job, that made the requests. The crate makes
no request, and nothing in the `onevcs` crate changes.

```rust
pub const SCHEMA_VERSION: u32 = 1;
pub const LABELS_ENV: &str = "ONEVCS_USAGE_LABELS";
pub const RUN_ID_LABEL: &str = "onepipeline.run_id";
pub const DIR_ENV: &str = "ONEVCS_USAGE_DIR";
pub const MACHINE_ENV: &str = "ONEVCS_USAGE_MACHINE";
pub const DISABLE_ENV: &str = "ONEVCS_USAGE_DISABLE";
pub const CI_INSTANCE_ENV: &str = "ONEVCS_USAGE_CI_INSTANCE";
pub const MANAGER_SESSION_ENV: &str = "ONEVCS_USAGE_MANAGER_SESSION";
pub fn root() -> Option<PathBuf>
pub fn machine() -> String
pub fn ci() -> Option<Ci>
pub fn rate_limit_source(route: &str) -> RateLimitSource
pub fn set_process_manager_session(id: &str)
pub fn manager_session() -> Option<String>
pub fn labels() -> BTreeMap<String, String>
pub fn set_process_labels(labels: &[(&str, &str)])
pub fn with_labels<T>(labels: &[(&str, &str)], f: impl FnOnce() -> T) -> T
pub fn child_env() -> Vec<(&'static str, String)>
pub fn record(record: &Record)
pub fn read(root: &Path, from: OffsetDateTime, to: OffsetDateTime) -> impl Iterator<Item = Result<Record>>
```

**The rules every writer and reader resolves one way**, each the first that answers:

- `root()`: `ONEVCS_USAGE_DIR`; `$ONEVCS_HOME/usage`; `~/.onevcs/usage`. Either variable
  set to the empty string answers `None`, as `onevcs` refuses an empty `ONEVCS_HOME`.
- `machine()`: a non-empty `ONEVCS_USAGE_MACHINE`; the host name; `unknown`.
- `ci()`: `None` unless `GITHUB_ACTIONS` is `true`; otherwise each field from the runner's
  own variable and `instance` from `ONEVCS_USAGE_CI_INSTANCE`, an unset one empty.
- `manager_session()`: what `set_process_manager_session` set;
  `ONEVCS_USAGE_MANAGER_SESSION`; `CLAUDE_CODE_SESSION_ID`; `CLAUDE_SESSION_ID`;
  `CODEX_THREAD_ID`; `CODEX_SESSION_ID`. A value not matching
  `^[A-Za-z0-9][A-Za-z0-9._-]{0,199}$` is passed over.
- `labels()`: the calling thread's `with_labels` scopes over the process's labels over
  `ONEVCS_USAGE_LABELS`, a JSON object of string to string. A label whose key does not
  match `^[a-z0-9][a-z0-9._-]{0,63}$`, or whose value is over 256 characters, is passed
  over.

A credential's fingerprint and type are the writer's to compute. `ONEVCS_USAGE_DISABLE=1`
writes nothing.

**The record** is one JSON object holding exactly the keys of
`crates/onevcs-usage/schema/record.v1.json`, generated from the types and held equal to
them; that file says what each key means. `record()` writes it as given except that:

- `manager_session` and `labels` are the two answers above, whatever the record holds.
- A free-form field longer than its bound is cut to its longest prefix that, followed by
  `…`, fits it, and `fields_truncated` is true. A bound counts the bytes of the serialised
  string, escapes included and quotes excluded. A route over its bound first has each path
  segment and query key cut to 32.
- Where the line would then exceed 4,096 bytes, newline included, label values are cut
  longest first (ties by key) and then labels are removed greatest key first, until it
  fits; `labels_truncated` is true and `labels_removed` counts the removed.

| Bounded field | Bytes |
| --- | --- |
| `machine` | 64 |
| `tool` | 24 |
| `tool_version` | 24 |
| `caller` | 64 |
| `method` | 10 |
| `route` | 128 |
| `operation` | 64 |
| `repository` | 100 |
| `manager_session` | 64 |
| `credential.type` | 24 |
| `rate_limit.resource` | 32 |
| `ci.repository` | 100 |
| `ci.workflow` | 64 |
| `ci.job` | 64 |
| `ci.run_id` | 20 |
| `ci.run_attempt` | 10 |
| `ci.instance` | 32 |
| `ci.runner_os` | 16 |

A request is never dropped for its size, and `record()` never fails its caller: an error
is swallowed. It takes no lock and makes one append-mode write, so concurrent processes
never interleave a line.

**The store**, under `root()`:

```
records/<YYYY-MM-DD>/<HH>.jsonl                  that UTC hour's records
records/<YYYY-MM-DD>/<HH>.jsonl.gz               the same lines, replacing the plain file
records/<YYYY-MM-DD>/<HH>.late-<unique>.jsonl    one record of that hour, written late
ci-cache/<owner>/<repo>/<artifact id>/           a fetched CI artifact's records/ tree
ci-cache/<owner>/<repo>/<artifact id>/artifact.json    when GitHub lets that artifact go
ci-cache/<owner>/<repo>/listing.json             that repository's artifacts as last listed
credential/<key>.json                            the token gh holds, as a fingerprint
owners/<fingerprint>.json                        the account one token belongs to
compaction.json                                  when the store was last compacted
compaction.lock                                  held by the one compaction running
compaction.json.lock                             held while compaction.json is replaced
```

This crate writes and reads `records/` alone. A record is late from 47 hours after its
hour **ended**, and an hour's plain file may be replaced from 48 hours after it ended, so
nothing is appended to a file being replaced. Where the compressed file exists a plain
file beside it is a leftover and is ignored; late files are always part of the hour.

`read()` answers each record of `from..to`, `to` excluded, once. What it cannot read — a
file, a record of another `schema_version`, a line that does not hold exactly the
schema's keys within their bounds — is an `Err` in its place, and it goes on after it.

Event kinds added: none.

## Amendment: `onevcs usage report`, where a window of GitHub quota went

```
onevcs usage report [--window WINDOW] [--resource NAME] [--by DIM,...] [--ci SCOPE [--refresh]] [--json]
```

The report answers from the records of the amendment above, read through
`onevcs_usage::read()`. `WINDOW` is `current` (the default: each owner's live window),
`last-exhausted`, the epoch second a window resets at, or `<from>..<to>`, each side an
epoch second or an RFC 3339 time. `SCOPE` is `<owner>/<name>[,...]` or `registered`. `DIM`
is `machine`, `manager-session`, `ci`, `tool`, `caller`, `kind`, `route`, `repository`,
`outcome` or `label:<key>`, and `machine,ci,tool,caller,kind` where none is named. It exits
0 whatever it could not read, naming it; 2 for a question it does not take, or an answer
standard output would not take.

```rust
// onevcs::usage
pub struct ReportRequest { pub window: WindowChoice, pub resource: Option<ResourceName>, pub by: Vec<Dimension>, pub ci: Option<CiRequest> }
pub enum WindowChoice { Current, LastExhausted, Reset(u32), Range(WindowRange) }   // FromStr, Display
pub struct WindowRange                                                             // new(from: u32, to: u32) -> Option<Self>
pub struct ResourceName                                                            // FromStr, as_str()
pub enum Dimension { Machine, ManagerSession, Ci, Tool, Caller, Kind, Route, Repository, Outcome, Label(LabelKey) }   // FromStr, Display, DEFAULTS
pub struct LabelKey                                                                // FromStr, as_str()
pub struct CiRequest { pub scope: CiScope, pub listings: Listings }
pub enum CiScope { Registered, Repositories(Vec<RepositorySlug>) }                 // FromStr
pub enum Listings { Kept, Refreshed }
pub struct Report                                                                  // Serialize, Display
pub fn report(request: &ReportRequest) -> Result<Report>
```

`Report`'s fields are private: its JSON and its text are its surface, and say the same.

The report is a published crate of its own, `crates/onevcs-usage-report`, which sends no
request and takes no lock itself: it asks the program it runs in. `onevcs::usage` re-exports
its types, naming a repository by `RepositorySlug`, and is that program's `Host`.

```rust
// onevcs_usage_report; WindowChoice, WindowRange, ResourceName, Dimension, LabelKey, Listings and Report are the types above
pub struct ReportRequest<Repository> { pub window: WindowChoice, pub resource: Option<ResourceName>, pub by: Vec<Dimension>, pub ci: Option<CiRequest<Repository>> }
pub struct CiRequest<Repository> { pub scope: CiScope<Repository>, pub listings: Listings }
pub enum CiScope<Repository> { Registered, Repositories(Vec<Repository>) }          // FromStr, where Repository is
pub trait Host {
    type Repository: Clone;
    type Error: Display;
    type Turn;                                                                      // a lock held until it is dropped
    fn slug(repository: &Self::Repository) -> &str;
    fn refusal(reason: String) -> Self::Error;
    fn registered(&self) -> Result<Vec<Self::Repository>, Self::Error>;
    fn get(&self, path: &str, token: Option<&str>) -> Result<Response, Unanswered>;
    fn download(&self, path: &str, limit: u64) -> Result<Vec<u8>, Unanswered>;
    fn signed_in_tokens(&self) -> impl Iterator<Item = String>;
    fn turn(&self, lock: &Path) -> Result<Self::Turn, Self::Error>;
    fn replace(&self, path: &Path, contents: &str) -> Result<(), Self::Error>;
}
pub struct Response { pub status: u16, pub link: Option<String>, pub body: String }
pub enum Unanswered { NotSent(String), RateLimited(String), Failed(String) }
pub fn report<H: Host>(host: &H, request: &ReportRequest<H::Repository>) -> Result<Report, H::Error>
```

**Windows and owners.** A window is one owner's `charged` readings of one resource whose
`reset` values lie within 60 seconds of each other, and the calls made in the hour before
them. Nothing is summed across owners or windows.

- Personal tokens (`classic-pat`, `fine-grained-pat`, `oauth`) whose `owners/` files name
  one account id are one owner, wherever their records came from. Every other token is its
  own owner, by fingerprint and type; calls with no credential are one, `unidentified`.
- A token whose account is unknown — a personal one with no known account, or type
  `unknown` — may share an account with any account or other such token whose window has
  the same resource and `limit` and a `reset` within 60 seconds. Two known accounts never
  share.

**Figures.** None is estimated.

- The total is the highest `used` of the window's charged readings that are not
  `ambiguous`, with the time of the call that carried it; unknown, with why, where there
  is none. It is `uncertain` where the window's readings differ about `reset`, and each
  `reset`'s highest reading is then given with its fingerprints. A `GET /rate_limit`
  reading sets no total, window or exhaustion, and is given beside the window.
- Recorded spend is the sum of `cost.amount`, in points for `graphql` and requests
  otherwise, and "at least" where a cost is a `lower-bound`. Each record's cost is decided
  by its basis: `not-run` (a `rate-limited` refusal or a `cached` answer) is 0; `uncharged`
  is 0, and is a `GET /rate_limit` or an authenticated REST request answered `304 Not
  Modified`, neither of which GitHub's documentation counts against the primary limit
  (its conditional-request documentation says so of the second); `counted` is any other
  REST request, unauthenticated `304`s included, at 1; `reported` is the `rateLimit.cost` a
  GraphQL response carried; and `lower-bound` is a GraphQL request that carried none, at
  1, its documented minimum.
- The remainder is the total less the recorded spend, never below 0, "at most" where the
  spend is "at least": spend the report did not read, attributed to nobody. Where other
  owners may be the same account it runs from the lowest to the highest remainder over
  every set of them that could be: a set's highest total less its combined spend.
- A `cached` record is no call. `rate-limited` calls are grouped apart, by
  `rate_limit_kind`; only a `primary` refusal, or a charged reading with 0 `remaining`,
  shows a window exhausted. A call with no reading counts against `graphql` for
  `/graphql` and `core` otherwise.

**Choosing.** A range answers every window overlapping it, each whole and as naming its
reset answers it. For a window named by reset, another owner's calls in the same hour are
listed with the reset to ask for. `last-exhausted` reads this machine's records alone,
within their 30 days, and where they show no exhausted window says so and sends nothing;
records it could not read on the way there are counted in `unreadable`, as any others are.

Nothing older than those 30 days is answered from this machine's store, whether or not a
compaction has deleted it yet. The report says the store holds none of it, and gives no figure
of this machine's for it: with `--ci` that part is answered from the CI jobs' records alone.

**What it sends**, 60 requests at most, the report giving the count:

- One `GET /user` for each personal token of this machine's own records in the windows
  answered whose account is not known, and which `GH_TOKEN`, `GITHUB_TOKEN` or
  `gh auth token` hands it: at most three ever per token, at least an hour apart, recorded
  before each is sent. None with `GITHUB_ACTIONS` set, or for a token whose `core` window
  is exhausted.
- With `--ci` only, `GET /repos/{owner}/{repo}/actions/artifacts?per_page=100`, newest
  first, until an artifact created before the hours asked about or one a kept listing
  covers; then `.../artifacts/{id}/zip` for each unexpired `github-usage-*` artifact whose
  span overlaps them and that is not kept. The hours are the one before the reset, or for
  a range from an hour before `<from>` to an hour after `<to>`. A kept listing taken after
  those hours ended, and reaching back past their beginning, answers without a request;
  `--refresh` lists again.

Every repository is listed before anything is downloaded. What the 60, a refusal or a rate
limit left unread is named, and the next report goes on from it.

**What it stores**, beside `records/` in the layout above, every object with
`schema_version` 1 and every time RFC 3339:

```json usage-owner
{"schema_version": 1, "state": "known", "account": {"id": 1, "login": "dana"},
 "attempts": 1, "last_attempt_at": "2026-12-18T20:00:00.000Z"}
```

`owners/<fingerprint>.json`: `state` is `known`; `none`, where GitHub named no account; or
`pending`, where it did not answer. `account` is null but for `known`. `known` and `none`
are final, as is `pending` after three `attempts`, until a person deletes the file.

```json usage-listing
{"schema_version": 1, "listed_at": "2026-12-18T20:00:00.000Z",
 "complete_from": "2026-12-18T10:00:01.000Z", "next_page": 59,
 "artifacts": [{"id": 1, "name": "github-usage-1797003013-1797003600-77-1-release",
                "created_at": "2026-12-18T10:05:00.000Z", "expires_at": "2027-03-18T10:05:00.000Z"}]}
```

`ci-cache/<owner>/<repo>/listing.json` holds the `github-usage-*` artifacts only, complete
back to `complete_from`. `next_page` is there only where the 60 cut the listing short, and
is the page the next report goes on from.

```json usage-artifact
{"schema_version": 1, "expires_at": "2027-03-18T10:05:00.000Z"}
```

`ci-cache/<owner>/<repo>/<artifact id>/artifact.json`, beside that artifact's `records/`,
says when GitHub lets the artifact go. An artifact's name is
`github-usage-<first>-<last>-<run_id>-<run_attempt>-<job>[-<instance>]`, `<first>` and
`<last>` the epoch seconds of its earliest and latest records. `*.lock` files under
`owners/` and `ci-cache/` hold nothing.

**What `--json` prints** is this object, `schema_version` 1. `groups` holds the calls that
agree on every dimension asked for, `tables` one split per dimension; a row of `ci` has the
job instance as its value, and a row of `manager-session` also `own` and `runs`, the calls
without and with the label `onevcs_usage::RUN_ID_LABEL`. Each `owner` is one of the three
forms shown, told apart by `kind`, and `primary`, `secondary` and `unspecified` are each
shaped as `answered` is.

```json usage-report
{
  "schema_version": 1, "asked": "1797000000..1797010000",
  "sources": {
    "machine": "workbench",
    "ci": {
      "repositories": [{"repository": "acme/alpha", "listed_at": "2026-12-11T17:59:00.000Z", "kept": false}],
      "jobs": [
        {
          "repository": "acme/alpha",
          "artifact": "github-usage-1797003013-1797003600-77-1-build",
          "job": {
            "repository": "acme/alpha", "workflow": "ci.yml", "job": "build",
            "run_id": "77", "run_attempt": "1", "instance": ""
          }
        }
      ],
      "not_listed": [{"repository": "acme/beta", "because": "…"}],
      "not_downloaded": [
        {
          "repository": "acme/alpha",
          "artifact": "github-usage-1797003013-1797003600-77-1-build", "because": "…"
        }
      ]
    },
    "requests": {"sent": 2, "account_lookups": 0, "listings": 1, "downloads": 1},
    "unreadable": 0
  },
  "windows": [
    {
      "reset": 1797003613, "from": "2026-12-11T17:40:13.000Z",
      "to": "2026-12-11T18:40:13.000Z", "exhausted_at": null,
      "sections": [
        {
          "owner": {"kind": "account", "login": "dana", "id": 1},
          "tokens": [{"fingerprint": "3fa1c09b", "type": "classic-pat"}],
          "resource": "core", "unit": "requests", "from": "2026-12-11T17:40:13.000Z",
          "reset": 1797003613, "exhausted_at": null,
          "total": {
            "used": 40, "limit": 5000, "read_at": "2026-12-11T17:59:00.000Z",
            "uncertain": false,
            "sequences": [
              {
                "reset": 1797003613, "highest_used": 40,
                "read_at": "2026-12-11T17:59:00.000Z", "fingerprints": ["3fa1c09b"]
              }
            ]
          },
          "total_unknown_because": null, "recorded_spend": {"amount": 1, "at_least": false},
          "remainder": {"low": 38, "high": 39, "at_most": false, "is": "spend not read here: …"},
          "may_be_one_account_with": [
            {
              "kind": "credential", "fingerprint": "81d2e7f4", "type": "classic-pat",
              "account_unknown": true
            }
          ],
          "rate_limit_endpoint": {
            "label": "GET /rate_limit", "used": 12, "limit": 5000, "reset": 1797003613,
            "read_at": "2026-12-11T17:59:00.000Z", "readings": 1
          },
          "labels_truncated": 0, "fields_truncated": 0,
          "answered": {
            "calls": 1, "spend": 1, "spend_at_least": false,
            "groups": [
              {
                "by": {"manager-session": "mgr-a"}, "calls": 1, "spend": 1,
                "spend_at_least": false
              }
            ],
            "tables": [
              {
                "dimension": "manager-session",
                "rows": [
                  {
                    "value": "mgr-a", "calls": 1, "spend": 1, "spend_at_least": false,
                    "share": 1.0, "own": {"calls": 1, "spend": 1, "spend_at_least": false},
                    "runs": [{"run_id": "run-a", "calls": 1, "spend": 1, "spend_at_least": false}]
                  }
                ]
              },
              {
                "dimension": "ci",
                "rows": [
                  {
                    "value": {
                      "repository": "acme/alpha", "workflow": "ci.yml", "job": "build",
                      "run_id": "77", "run_attempt": "1", "instance": ""
                    },
                    "calls": 1, "spend": 1, "spend_at_least": false, "share": 1.0
                  }
                ]
              }
            ]
          },
          "rate_limited": {
            "calls": 0,
            "primary": {"calls": 0, "spend": 0, "spend_at_least": false, "groups": [], "tables": []},
            "secondary": {"calls": 0, "spend": 0, "spend_at_least": false, "groups": [], "tables": []},
            "unspecified": {"calls": 0, "spend": 0, "spend_at_least": false, "groups": [], "tables": []}
          }
        }
      ],
      "other_windows": [
        {
          "owner": {"kind": "unidentified"}, "resource": "core", "reset": 1797004213,
          "calls": 2, "highest_used": 7, "limit": 5000,
          "read_at": "2026-12-11T17:59:00.000Z"
        }
      ],
      "nothing_recorded": null
    },
    {
      "reset": null, "from": "2026-12-11T19:00:00.000Z", "to": "2026-12-11T20:00:00.000Z",
      "exhausted_at": null, "sections": [], "other_windows": [],
      "nothing_recorded": {
        "total": null, "remainder": null,
        "because": "this machine recorded no GitHub call in this window, …"
      }
    }
  ],
  "statements": ["…"]
}
```

Event kinds added: none.

## Amendment: every `gh` request recorded, by `onevcs` and behind a `gh` shim

```
onevcs gh [ARGS...]
onevcs usage shim install --dir DIR
onevcs usage shim remove --dir DIR
```

Each request of every `gh` that `onevcs` starts, and of every `gh` found through an installed
shim, is one record of the amendment above, written to the store of the machine or CI job
that made it. Recording sends GitHub nothing, and a record that cannot be written is never
heard of: the call is made, and answered, as it would have been.

```rust
// onevcs::usage
pub fn pass_through(arguments: &[OsString]) -> Result<ExitStatus>
pub fn install_shim(directory: &Path) -> Result<Vec<PathBuf>>   // the files written
pub fn remove_shim(directory: &Path) -> Result<Vec<PathBuf>>    // the files deleted
```

**What a request is recorded from.** `gh` is run with `GH_DEBUG=api`, and its debug output is
read and taken out again: whoever asked is shown what `gh` writes under their own `GH_DEBUG`
or `DEBUG`, and nothing else `gh` writes, reads or exits with changes. At a terminal `gh` draws
no progress indicator, because its standard error is a pipe. A process `gh` leaves holding that
pipe is waited for 200 ms at most.

- A request `gh` answered from its own cache — it sent `X-Gh-Cache-Ttl` or was asked for with
  `gh api`'s `--cache`, and the answer's `Date` is before it — is `cached`. Requests in flight
  at once are each `ambiguous`.
- A request to a host that serves no GitHub API, as the storage a download is redirected to,
  is not recorded.
- `rate_limit_kind` is `secondary` where GitHub's message says so, or it sent a `Retry-After`
  with requests remaining; `primary` where none remain or its message names the rate limit;
  and null for a 429 that says neither.
- `credential` is the token of `GH_TOKEN`, else `GITHUB_TOKEN`, else the one `gh auth token`
  answers, which sends no request. That answer is kept, as a fingerprint, in
  `credential/<key>.json` under the store's root, `<key>` naming where `gh` keeps its
  configuration, and asked for again only once `gh`'s `hosts.yml` has been written since. It is
  null where the caller wrote an `Authorization` header of their own, and for a host other than
  github.com's.

**Who it is recorded as.** A `gh` `onevcs` started is `tool: onevcs`, its `caller` the program
`onevcs` runs in, with three labels over the inherited ones: `onevcs.verb`, the command as it is
typed without options or operands, or the library operation where no command renders it; and
`onevcs.identity` and `onevcs.branch` where the operation is about one. One behind the shim is
`tool: onevcs-gh`, its `caller` the parent process, best effort.

**`onevcs gh`** runs the real `gh` with exactly the arguments given, `--help` included, on this
process's own standard input and output, and exits as it does; signals sent to `onevcs gh` reach
it. The real one is `ONEVCS_USAGE_REAL_GH`, an absolute path, where that is set, else the first
`gh` on `PATH` that is no shim. Where there is none it exits `127`, as a shell does.

**The shim** is a `gh`, and on Windows a `gh.cmd` too, that runs `onevcs gh` by the absolute path
of the `onevcs` that installed it, while that is an executable file. Where it is not — that
`onevcs` was removed — the shim runs the real `gh` with the same arguments and standard streams
and exits as it does, recording nothing: `ONEVCS_USAGE_REAL_GH` where that is set, else the
first `gh` on `PATH` that lies outside the shim's own directory and carries no shim's mark.
Where there is none it exits `127` with a message naming the `onevcs` that is gone and the `gh`
that is missing, and never runs itself. `install` makes `DIR` where it is not there, replaces a shim
already in it, and refuses with exit 2, writing nothing, where either name is anything else.
`remove` deletes the shim alone, and refuses where all that is there is somebody else's `gh`.
Both print each file they wrote or deleted. `ONEVCS_USAGE_DISABLE=1`, or the real `gh`'s own path,
goes past it.

`ONEVCS_USAGE_CAPTURED_BY` is `onevcs`'s own, set on every `gh` it records, so that a shim
between the two records nothing again. Nothing else is to set or read it.

Event kinds added: none.

## Amendment: `onevcs usage compact`, which keeps a machine's store to 30 days

```
onevcs usage compact
```

The store of the amendments above keeps raw records alone, and no summary is ever made of them.
One compaction, by the time in UTC when it runs:

- replaces each hour's `<HH>.jsonl` with `<HH>.jsonl.gz`, the same lines, from 48 hours after that
  hour ended;
- deletes each `records/<YYYY-MM-DD>/` from 30 days after that day ended, with all it holds. A
  late file is left as it is until then;
- deletes each `ci-cache/<owner>/<repo>/<artifact id>/` whose `artifact.json` gives an `expires_at`
  that has passed, and what a report that was ended left there of an artifact it was unpacking or a
  listing it was replacing, and nothing else of the cache. `listing.json`, `owners/` and `credential/` are kept.

It asks GitHub nothing and writes nothing outside the store: what a link in it leads to is left
alone, and a lock file that is a link is refused, by it and by a report. It prints one line saying
how much of each it did and exits 0, or 2 naming the first file it could not read, write or delete, once it has
done the rest.

```rust
// onevcs::usage
pub fn compact() -> Result<Compaction>
pub enum Compaction { Finished(Compacted), AlreadyRunning }                        // Display
pub struct Compacted { pub hours_compressed: u64, pub days_deleted: u64, pub ci_artifacts_deleted: u64 }
```

**What may run beside it.** Recording and a report's read of `records/` take no lock, and each
record is counted once at every moment: the compressed file appears whole before the plain one
goes, and `read()` ignores the plain one from then on. One compaction runs at a time, holding
`compaction.lock`; one started meanwhile says so, does nothing and exits 0. An artifact is deleted
under its repository's `listing.lock`, which a report holds while it fills or reads one. A
compaction that was ended is finished by the next.

**What starts it.** An `onevcs` process that recorded a request and finds the last compaction 24 or
more hours old starts one `onevcs usage compact` and does not wait for it. A store never compacted
is due once it holds an hour to compress or a day to delete. A program that links the library starts none:
it calls `compact()`.

```json usage-compaction
{"schema_version": 1, "compacted_at": "2026-12-18T20:00:00.000Z",
 "started_at": "2026-12-19T20:00:00.000Z"}
```

`compaction.json`: `compacted_at` is when the last one finished, absent where none has.
`started_at` is when a recording process last started one, absent once one has finished; no other
is started for an hour after it, however many record at once. A file that cannot be read says neither.

Event kinds added: none.

## Amendment: the `github-usage` action, which keeps a CI job's calls with the job

```yaml usage-ci-step
- uses: nickderobertis/onevcs/actions/github-usage@v<release>
```

The first step of a job that calls GitHub through `gh`, `onevcs` or `onetaskgraph`, on Linux,
macOS or Windows. It has no input to set, no output, and is given no token.

- **Before the job's steps** it installs the `onevcs-cli` of its own release from the npm
  registry, puts the shim of the amendment above first on the job's `PATH`, and sets
  `ONEVCS_USAGE_DIR` to `$RUNNER_TEMP/github-usage` and `ONEVCS_USAGE_CI_INSTANCE` to the job's
  instance key. That is `c<check_run_id>` where the runner gives `job.check_run_id`;
  `m<job-index>-<hash>` elsewhere, the hash the first 8 lowercase hexadecimal digits of the
  SHA-256 of the matrix values as RFC 8785 canonical JSON; and empty for a job with no matrix.
- **After them, whether or not the job failed,** it prints `onevcs usage report` over that store,
  from when it began to that moment, to the job's log and step summary, and uploads the store's
  `records/` as the job's artifact, under the name given above and for the repository's own
  retention. A job that recorded no call uploads nothing. Where there is no Actions artifact
  service it says so and leaves the records where they are.

The `instance` of a job by what its contexts hold:

```json usage-ci-instances
[
  {"job": {"check_run_id": 48211733052}, "strategy": {"job-index": 0}, "matrix": {"shard": 1}, "instance": "c48211733052"},
  {"job": {"check_run_id": 48211733053}, "strategy": {"job-index": 1}, "matrix": {"shard": 2}, "instance": "c48211733053"},
  {"job": {}, "strategy": {"job-index": 0}, "matrix": {"shard": 1}, "instance": "m0-74a59174"},
  {"job": {}, "strategy": {"job-index": 1}, "matrix": {"shard": 2}, "instance": "m1-bf9b6112"},
  {"job": {}, "strategy": {"job-index": 2}, "matrix": {"os": "linux", "node": {"version": 22, "10": "x", "9": "y"}, "arch": ["x64", true], "10": null}, "instance": "m2-a085ae93"},
  {"job": {"check_run_id": 48211733054}, "strategy": {"job-index": 0}, "matrix": null, "instance": "c48211733054"},
  {"job": {}, "strategy": {"job-index": 0}, "matrix": null, "instance": ""}
]
```

It sends GitHub's API no request. Whatever of it fails is a `::warning::` naming what could not
be done, and never fails the job. What a job's tools send without `gh`, `onevcs` or
`onetaskgraph` is not recorded.

Event kinds added: none.

## Amendment: a rewritten branch replaces its head on the origin, under a lease

A branch whose history was rewritten, to remove data that must not stay in it for example,
had no verb to reach its origin, only a raw forced push that nothing checks or records.
Rewriting stays the caller's: the verb filters and changes no content. Additive.

```
onevcs replace-branch <BRANCH> --repo <REPO> --expect <COMMIT> --with <COMMIT> [--term-scope <IDENTITY>]... [--term-scope-empty]
```

```rust
pub struct ReplaceBranchRequest {
    pub repo: String,           // an identity key, an alias, an origin URL or a path
    pub branch: String,
    pub expected_head: String,  // the lease: a complete commit id
    pub rewritten: String,      // a complete commit id
    pub term_scope: TermScope,  // omitted on the wire when Registry
}
pub struct ReplacedBranch {
    pub identity: String,
    pub branch: String,
    pub remote: String,
    pub old_head: Sha,
    pub new_head: Sha,
}
/// The library form of `onevcs replace-branch`.
pub fn replace_branch(providers: &Providers<'_>, request: &ReplaceBranchRequest) -> Result<ReplacedBranch>;
```

- **The push is `--force-with-lease` on `expected_head`** and writes that one ref. It runs
  the repository's own `pre-push` hook in a tree at the rewritten commit, with the
  comparison remote and base a publication hands it, and is held to the public boundary
  first like every other write to a remote. The rewritten commit is found in any registered
  checkout or session clone of the identity, whether or not a branch names it. That one
  only supplies the commit: the origin and the hook are the publication checkout's.
- **It refuses, pushing nothing**: a base branch (the identity's registered base, or the
  branch the origin's own `HEAD` names when asked), a rewritten commit no repository of the
  identity has, one equal to the expected head, and a value that is no complete commit id,
  as `Invalid` (exit 2); an origin that has the branch anywhere else or not at all, before
  the hook runs or by the time the push reaches it, as `SyncConflict` naming the lease (exit
  3); and a push the hook or the origin turned down, as `PushRejected` (exit 1). An origin
  that will not say what its default branch is, or that no longer has the registered base,
  refuses the verb as `Invalid` (exit 2).
- **It opens, closes, edits and merges no change request.** One already open on the branch
  is left to the host, which shows it on the new head.
- **The old commits are not erased.** They stay readable on the host by commit id and in any
  fork or clone, and this host's own copies of the branch are left as they were.

Event kinds added: `branch-replaced`.

- `branch-replaced`: `{identity, branch, remote, old_head, new_head}`, at `development`,
  once the origin took the push and never for a refusal. It is written to the branch's own
  session stream where a session record names the branch, and otherwise to
  `replace-branch-<slug>`. It is not `push`, whose one producer is a publication, and no
  `gate-run` is recorded, which is a publication attempt's.

## Amendment: a checkout's state, read through onevcs with no registry

A consumer that reaches git only through `onevcs` — `onebudgetspec`'s history provider is
the first — has to say which repository a checkout is, what it has checked out and whether
it holds uncommitted work, and the history reads above answer none of the three. They are
answered beside them, as one read of a checkout by its path. Additive: no existing type or
answer changes.

```rust
// onevcs::history — a checkout's state, from the checkout alone.
pub enum HeadRef { Branch(String), Detached }
#[non_exhaustive]
pub struct CheckoutState {
    pub identity: Option<String>,  // the normalized origin; None with no origin
    pub head: Sha,
    pub head_ref: HeadRef,
    pub clean: bool,               // nothing modified, staged or untracked
}
pub fn checkout_state(repo: &Path) -> Result<CheckoutState>;
```

- **Every answer is the one the rest of `onevcs` gives for the same checkout.** `identity`
  is the URL git fetches `origin` from (`url.<base>.insteadOf` applied) normalized as
  registration normalizes it — `github.com/owner/name` for any HTTPS, SSH or scp spelling,
  the canonical path for a local one — so it is the key `onevcs register` would record;
  `None` where no `origin` is configured, and a blank one is refused. `head_ref` is the
  branch's short name, or `Detached`. `clean` is false for any modified, staged, deleted or
  untracked path and true otherwise, ignored paths aside: the rule every verb that refuses
  a dirty worktree applies, asked without refreshing the index.
- **Nothing in it reads the registry or anything else under `ONEVCS_HOME`**, as for the
  history reads above, so it answers on a host with no onevcs state and leaves a state root
  exactly as it found it.
- **What is not a checkout is refused as `Invalid`**: a path outside any git repository,
  and a checkout whose `HEAD` names no commit yet.

Event kinds added: none.

## Amendment: recorded facts are turned into web addresses: `web_link` and `onevcs link`

A program that kept a repository, a commit, a path or a change number, and no longer has
the checkout, points a person at the page it was about without learning how a code host
spells its pages. `file_link` above keeps its behaviour: it proves what a live worktree's
file links to, and this proves nothing about what the host carries. Additive:
`UnlinkedReason` gains `Invalid`, and `history::ChangeNumber` is serialized, as its number.

```rust
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum LinkRequest {
    File    { repository: String, revision: String, path: String, lines: Option<(u32, u32)> }, // 1-based, inclusive
    Commit  { repository: String, commit: String },
    Compare { repository: String, base: String, head: String },
    Change  { repository: String, number: ChangeNumber },
}
#[serde(untagged)]
pub enum LinkAnswer { Linked { url: String }, Unlinked { reason: UnlinkedReason } }
pub fn web_link(request: &LinkRequest) -> LinkAnswer;
```

```
onevcs link
```

It takes no arguments. It reads the first document below on standard input and
prints the second, one answer per request in order; `lines` is optional.

```json
{"schema_version": 1, "requests": [
  {"kind": "file", "repository": "github.com/acme-corp/hosted", "revision": "v1.2.0", "path": "docs/with space.md", "lines": [3, 9]},
  {"kind": "file", "repository": "github.com/acme-corp/hosted", "revision": "main", "path": "README.md"},
  {"kind": "commit", "repository": "https://github.com/acme-corp/hosted.git", "commit": "0123456789abcdef0123456789abcdef01234567"},
  {"kind": "compare", "repository": "ssh://git@github.com/acme-corp/hosted.git", "base": "v1.1.0", "head": "v1.2.0"},
  {"kind": "change", "repository": "git@github.com:acme-corp/hosted.git", "number": 42},
  {"kind": "change", "repository": "/srv/git/hosted.git", "number": 42},
  {"kind": "commit", "repository": "github.com/acme-corp/hosted", "commit": "not a commit"}
]}
```

```json
{"schema_version": 1, "answers": [
  {"url": "https://github.com/acme-corp/hosted/blob/v1.2.0/docs/with%20space.md?plain=1#L3-L9"},
  {"url": "https://github.com/acme-corp/hosted/blob/main/README.md"},
  {"url": "https://github.com/acme-corp/hosted/commit/0123456789abcdef0123456789abcdef01234567"},
  {"url": "https://github.com/acme-corp/hosted/compare/v1.1.0...v1.2.0"},
  {"url": "https://github.com/acme-corp/hosted/pull/42"},
  {"reason": "no-web-host"},
  {"reason": "invalid"}
]}
```

- **`repository` is a normalized identity (`host/owner/name`) or any remote address git
  accepts**: `https`, `http`, `ssh` and `git` URLs, and `[user@]host:owner/name.git`. A
  host this build builds no link for (any but `github.com`) and a local path answer
  `no-web-host`.
- **`invalid` is a value that cannot be what its field names**: a `github.com` address
  that names no `owner/name`; a revision (`revision`, `commit`, `base`, `head`) that git
  would take neither as a commit id nor as a branch or tag name, so `HEAD~1` is one; a
  path that is not repository-relative, or has an empty, `.` or `..` segment; and lines
  that start at 0 or end before they start. One refused request leaves the others
  answered. Whether the page exists is not asked.
- **A credential inside a remote address never appears in an answer**, nor in anything the
  command says: a refusal names where the document is wrong and quotes none of it.
- **Each segment of a path or a revision is percent-encoded**, as `file_link` encodes a
  path. A link to lines carries `plain=1`, because GitHub renders some files, Markdown
  among them, as documents with no lines to point at.
- **The command exits 0 whenever the input could be read, whatever was answered, and 2
  when it could not**, printing nothing on standard output: input that is not JSON, another
  `schema_version`, no `requests` list, or a request that is not a `LinkRequest` (an
  unknown `kind`, a missing field, a value of another type, a change number of 0), which
  is named by its position from 0. A key this build does not know is ignored.
- **Neither contacts a host, starts git, or reads or writes onevcs's state directory**, so
  both answer after the checkout is gone, with no `git` or `gh` installed.

Event kinds added: none.

---

### Shared event envelope (the shape is `onemessagebus`'s; the words in it are this crate's)

Every process in the stack emits NDJSON, one envelope shape, which is `onemessagebus`'s generic `Envelope` over each producer's own vocabulary — this crate's is declared in `crates/onevcs/src/vocabulary.rs` and exported at the paths below; `onemessagebus`'s `docs/contract.md` is the one source of the fenced text below, which stays here as a copy of it:

```json
{"v": 1, "ts": "<RFC3339, millisecond, UTC>", "stream": "<unique id per producing process>",
 "seq": 42, "source": "agentgraph|vcs|pipeline", "kind": "<event kind>",
 "labels": {"run_id": "R", "round": 2, "node": "service", "step": "implement",
            "member": "worker", "persona": "engineer"},
 "payload": {}, "artifacts": [{"id": "a-91", "kind": "log", "bytes": 21400}]}
```

- `seq` is a u64, monotonic per `stream`. Merge order across streams is `(ts, stream, seq)`; a consumer detects loss via per-stream seq gaps. No cross-stream ordering promises beyond timestamps.
- `labels`: the reserved keys shown plus free-form extras; producers stamp what they know, enrichers never rewrite.
- Bounded payloads: payload text fields truncate at 4096 bytes with `"truncated": true`. Large evidence (gate logs, check logs, transcripts) is an artifact: stored by the producing library, referenced by id, fetched via that library's CLI.
- Redaction of credential-shaped values happens before an event or artifact leaves the producing library.
- Text output mode is a deterministic rendering of the same events, never separate content.
- A cross-repo contract test asserts this crate's envelope serialization against the spec fixtures committed in docs/contract.md.

### onevcs contract

VCS + remote-host abstraction with a trait seam, plus a rules system. Host-neutral vocabulary: the review unit is a **change request** (GitHub maps it to a pull request; GitLab later to a merge request).

```rust
pub trait Vcs {                        // impl now: Git
    fn resolve_identity(&self, origin_or_path: &str) -> Result<Identity>;
    fn open_session(&self, req: SessionRequest) -> Result<Session>;
    fn adopt_session(&self, token: SessionToken) -> Result<Session>;
    fn preserve(&self, s: &Session, provenance: Provenance) -> Result<PreservedBranch>;
    fn recoverable(&self, scope: Scope) -> Result<Vec<Recoverable>>;
}
pub trait RemoteHost {                 // impl now: GitHub (via gh)
    fn authenticated_user(&self) -> Result<String>;
    fn open_change(&self, req: ChangeSpec) -> Result<ChangeRequest>;
    fn find_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>>;
    fn change_checks(&self, cr: &ChangeRequest) -> Result<Vec<Check>>;  // name, status, conclusion, required: bool
    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> Result<ArtifactId>;
    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> Result<MergeOutcome>;
}
pub struct ChangeRequest { pub id: ChangeId, pub url: Url, pub head_sha: Sha, pub base: String }
pub struct Session {   // per-run shared clone + worktree, occupancy-leased
    pub token: SessionToken, pub worktree: PathBuf, pub branch: String, pub base: String
}
```

Registry: versioned JSON (v5 = ai-orchestrator's v4 identities/checkouts + rules reference), atomic replace under process-shared locks, lazy migration from v2-v4.

Rules (YAML, first match wins):

```yaml
version: 1
rules:
  - match: {host: github.com, owner: acme-corp, name: "*"}
    publication: change-open          # local-direct | change-open | change-auto | change-direct
    approvals: required               # required | none
    gate: {kind: checks}              # checks | pre-push | command: [...]
  - match: {path: "~/projects/*"}
    publication: local-direct
    gate: {kind: pre-push}
default: {publication: change-open, approvals: required, gate: {kind: checks}}
```

Legacy mapping: team -> change-open + approvals required; single-owner local -> local-direct; single-owner remote -> change-auto. A per-run explicit policy may narrow (change-auto -> change-open) but never widen past `approvals: required`. Stack metadata fields are host-neutral: `change_url`, `change_base`.

CLI:

```
onevcs register PATH [--origin URL] | repos [--audit-gates] | resolve REPO
onevcs session open REPO [--branch B] [--base B] [--execution-checkout ALIAS]
onevcs session adopt TOKEN | session close TOKEN
onevcs session holders REPO [--json]
onevcs publish TOKEN [--policy P] [--title T]
onevcs recover BRANCH --repo PATH | recoverable [--json]
onevcs integrate BRANCH... [--push] | sync [BRANCH]
onevcs events TOKEN [--follow] | artifact cat ID
onevcs rules check REPO
```

`publish` exit: 0 merged or change-open per policy; 1 gate/checks failed (stream names the check, artifacts carry logs); 2 invalid; 3 sync-conflict after bounded resolve-and-requeue.

Event kinds: `session-opened`, `fetch`, `lock-wait` (identity, elapsed, queue_position), `lock-acquired`, `gate-started`, `gate-verdict` (pass/fail, log artifact), `commit-preserved` (provenance kind), `push`, `change-opened` (url, host kind), `change-check` (name, required, status transition, conclusion, log artifact on completion), `change-merged`, `merge-queued`, `merge-completed`, `recovery-attested`, `sync-conflict`, `session-closed`.

Ported invariants: publication checkout never worked in / ff-only; per-run `--shared --no-checkout` clones with gc protection on lenders; flock queueing with fetches outside exclusive sections; every git command bounded by timeout; newest-3 dead-run retention; dirty adoption -> incomplete-step commit; one commit per base advance with `Recovered-Incomplete` trailers; gate environment passthrough (`comparison_env`) so a publishing push replays the worker's judged verdict.
