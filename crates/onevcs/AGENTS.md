# The crate

Instructions that are true of `crates/onevcs` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

## The public surface is the contract, and the rest is private

`src/lib.rs` exports exactly what the approved contract names. Everything the
implementation needs beyond that is a private module, so a new seam is added
behind the surface rather than beside it.

## The two interfaces are reached through `Providers`, never named

Nothing outside `providers.rs` names `Git` or `GitHub`. A command takes its
implementations off the `Providers` it was handed, `run` is
`run_with(cli, Providers::real())`, and a publication asks
`context.hosting.for_repo(slug)` for the host it lands a change with. Reaching for
a concrete implementation at a call site is what made both traits decorative for
three releases; `grep 'dyn Vcs'` and `grep 'dyn RemoteHost'` are how you check
they still are not.

The seam covers the session record too, and that is what makes it whole: `Vcs`
owns reading a session, closing it, and publishing it, so a session a supplied
implementation opened is a first-class session in every command that takes one.
It was not always so — the record was written by `Git` directly, and `publish` and
`session close` therefore refused a provider-opened session as a session nobody
opened. Anything that reaches for `workspace::load` from a command is that bug
coming back. The one read of it outside `Git` — `change.rs` resolving a stacked
session's publication base — asks the seam first and consults the record only where
it names the session the seam answered with, so a provider-opened session is never
refused for lacking one.

`tests/e2e/seam.rs` holds each command to the implementation it was handed: with a
provider that knows the answer it succeeds, with one that does not it fails, which
cannot happen if the command never asked.

## Both surfaces, one decision

**Every command has a typed library operation, and the CLI is a rendering of it.**
`app.rs` calls one operation and turns what it hands back into stdout, stderr and an
exit code; it decides nothing else. A consumer that had to parse that stdout is why
the values exist, so a failure the CLI reports as a non-zero exit is a
`PublishOutcome::Failed` rather than an `Err` — the two surfaces cannot disagree
about which failures are which. `tests/e2e/library.rs` drives them against the
commands' own output, and twice over for the publication path: on the providers and
on real `Git` + `gh`.

`ops.rs` is where the operations that had no home of their own live — the ones whose
body used to sit inside a handler, or which composed two private modules and a
rendering. One that belongs to a module (a publication, a session, a pool, a release)
stays there and is re-exported from `lib.rs` beside them.

`every_command_renders_a_typed_library_operation` in `tests/contract.rs` is what
keeps it true: it reconciles the parser's leaves against a table naming the operation
each one renders, so a command added with its operation buried inside its handler
fails the gate. Adding a command means adding both, and the row.

Two of those operations are shaped by a decision worth not undoing. `work_status`
answers a `StatusReport` whose sections stay **private**: the report is a document
versioned by `status::REPORT_VERSION` and held to checked-in goldens, and its two
renderings — `render()` and `Serialize` — are its surface, so the shape can keep
moving without this crate owing semver on a dozen types. And `EventLines` is a
*second* reader of a stream on purpose: `EventStream` hands back values and refuses a
line that is not one, while `EventLines` hands back the file as its writers left it,
which is what `onevcs events` prints.

Reading events takes a filter on both surfaces — `EventStream::open_filtered` and
`onevcs events --filter` — and the grammar is **`onemessagebus`'s**, shared with
`oneagentgraph` and `onepipeline`. The envelope's *shape*, the filter grammar, the
payload bound, the redaction tables, and the emitter and reader over a stream are
that crate's, generic over a vocabulary. The **words** are this crate's:
`vocabulary.rs` declares the `Vocabulary` implementation — the source word `vcs`
(`SOURCE_WORD`), the four phases, the six reserved labels, and what a matcher may
ask of them — and `event.rs` re-exports the bus's types over it. What else stays
here is `EventKind`, the phase each kind belongs to, where streams and artifacts
live, and what a reader refuses. Do not extend the *grammar* here: a change to it
is a proposal to the bus's owner. The vocabulary is ours, and every change to it
moves bytes on a wire three repositories read — `tests/recorded/` is the stream a
real publication wrote before the vocabulary moved, and `tests/recorded.rs` holds
this build to reading it back and re-serializing it with no byte changed.

`Source` is the bus core's **open** newtype, so a filter naming a word this crate
does not produce is admitted and matches nothing of this crate's, rather than being
refused as an unknown variant. That is deliberate: a consumer merging several
producers writes one filter for all of them.
Two rules follow from what filtering is for. A filter decides
which events a consumer *wants*, never which lines of a file are worth reading, so
it is applied after the refusals — a stream that is not what a writer left is
refused whichever events were asked for. Every reader of a stream's *values* goes
through `stream::attributed` (or `attributed_record`, for a record `stream::Reader`
already parsed), which is where those two refusals live, so `--filter`, `EventStream`
and `status` cannot come to differ about which line is unreadable or whose event it
is. And the command prints the producer's own line rather than a re-serialization of
what it parsed, so a filtered read is a subset of an unfiltered one byte for byte.

**Every stream is written through `Emitter::shared`, a session's included.** A
session's stream is written by one process after another, and each continues the
series the previous one left; the bus's single-writer emitter counts from zero in
memory and would restart it. Numbering from the file under its lock is what keeps
one gapless series per stream.

## An event names its phase, and a session read is scoped by it

Every envelope carries the `phase` of a change's life its producer stamped it with,
and the filter grammar matches it. Four things about that are easy to undo.

- **The producer stamps it, and `push` is the reason there is a producer at all.**
  `Phase::of` answers for every kind but two; a push's phase is a fact about the branch
  it updated, so `record_push` takes one from its caller — `Phase::Development` for the
  session's own branch, `Phase::Integrate` for the base a `local-direct` squash lands
  on and the base a merge train advanced. `Stream::emit_push` is the only way to emit
  one. A `gate-run`'s is its gate's (`gate_run::Gate::phase`: `pre-push` is integrate,
  `required-checks` review), and `Stream::emit_gate_run` is the only way to emit one —
  it also fixes the run's `attempt`, once per publication, off the stream itself.
- **The field is additive inside `v: 1`, and stays additive.** An envelope written
  before it existed reads at the phase its kind decides (`Line::of` in `event.rs`,
  which every stream reader goes through), and a build that predates it reads one
  carrying it — which `compat/` proves against a released `onevcs` from the registry
  rather than against this build's own reader. `tests/golden/stream-v0.23.0.ndjson`
  is a stream written before the shared envelope was adopted, and
  `tests/e2e/filter.rs` holds every filtered read of it to what that build answered.
- **Which phases a session *has* is derived, never configured.** `stream::supported`
  answers it from the session record, the resolved merge policy, and whether anything
  — `$ONEVCS_HOME/releases.yml` or the repository's own declaration — resolves a
  release target. Every way it can fail to reach an answer **widens** the set,
  because a read that quietly left events out is indistinguishable from a session
  that never wrote them; a declaration this build could not read is one of those
  ways, and is why the emptiness of the target list alone does not rule the phase
  out. Naming an unsupported phase
  is refused where it is named; naming none drops it in silence.
- **The release correlation is a join `onevcs` makes so a consumer never has to.**
  Where the release phase is supported, `EventStream` also hands back that identity's
  `release-observed` and `release-acknowledged` events whose `landing_commit` is this
  session's own landing, at the producer's own `stream` and `seq`. The address of
  that stream is spelled once (`stream::releases_token`) and never rendered — a
  refusal about one of its lines names the *identity*. `release-probed` is not
  correlated: the session's own stream already carries the probes its publication
  ran. The set grows after `session-closed`, so the reader re-reads that file rather
  than advancing a cursor over it — a landing commit becomes knowable long after the
  events were written. Which is also why the *landing* question is asked on every read
  that has an un-handed candidate, rather than only when that record has moved: the two
  halves become true independently, so a reader that remembered "these did not match"
  would answer from the last time the record moved and drop a release recorded while
  the landing could not yet be read.

## A session's own change request, after it exists

`change.rs` is three thin calls over the host — `session_change`, `describe_change`,
`ready_change` — each addressed at **the session's own change request**, the one
`publish` would open or adopt for that session, so no caller names a URL. `onevcs
change show|describe|ready` are renderings of them, and `onevcs publish TOKEN
--draft` is how a session opens that change request as a draft it holds while its
work is still being made. Seven things are easy to undo.

- **Which change request that is, `publish` decides, and the verbs ask the same
  computation.** The session's record names the base it was opened against; what
  its change request targets is the base its publication *resolves* — for a stacked
  session, the root once the root carries the change below. `publish::session_target`
  is that resolution, made after the same fetch a publication makes, and it is the
  one thing `change.rs` reaches the state root for: `Addressed::of` takes the session
  off the `Vcs` seam first and consults the `Git` record only where it names that
  same worktree and branch, because a stack is a thing only `Git` records and the
  interface has no word for it. A session a supplied `Vcs` opened has no such record
  and publishes into the base its own record names. Reading the recorded base here
  instead is how `change show` answered *none* for a change request the draft
  publication had just opened. `status` is the fifth reader of the same computation:
  asked of a session token or of a branch a session record holds, `status::run`
  asks the host about that resolution's base rather than the one it derives for a
  URL or a commit (the `Change-Base` trailer, then the root) — which on a stacked
  session whose change below is still open named a change request nobody opened and
  reported a held draft as *closed without landing*. It takes the read-side form,
  `standing_target`, because a read must not move the copy it reads: `status`
  fetching the session's clone turned a landing that was undecidable from a copy
  that had not seen the base move into a decided one for the very next read
  (`landing::a_copy_no_store_can_be_lent_to_answers_unknown_rather_than_no`). Where
  that resolution refuses, the host is not asked about some other change request;
  the checks section says why, naming the session.
- **A replay moves the record, so the stack is not resolved twice.** Replaying a
  stacked branch onto the root takes the tip it was cut from out of its history, and
  nothing can recognise the stack on that branch again — so `run_for_session` writes
  the root as `change_base` and clears `stack_tip` the moment a publication lands
  there. Every later read and publication of that session then resolves the root
  directly; without the write, the next one compared the branch against a branch
  below that had landed and gone. `Git::session` and `preserve_into` judge a branch's
  provenance against that same resolution (`publish::standing_target`, the read-side
  form that asks the remote nothing) for the same reason.
- **Nothing here opens a change request.** `describe_change` and `ready_change`
  refuse a session with none, naming `publish --draft`; `session_change` answers
  `None`. A verb that opened one on the way would be a second publication path.
- **`DraftReason` is one enum with two kinds, and the kind is the wire.** The
  `awaiting-release` variant is the four fields a fast-adoption publication always
  carried; `held` is the session's own. `change-drafted` carries the reason's
  serialized form — `kind` and the fields of that kind — and `status` reads it back
  by `kind`, treating a payload with none as the one kind there was. Every refusal a
  draft can meet (`local-direct`, a change already open for review) is spelled per
  variant through `DraftReason::asked_for`.
- **A held draft leaves the session record open.** `run_for_session` closes the
  record on every successful publication except a `ChangeDraft` under `Held`: the
  worker is still in the worktree, and `workspace::reclaim` protects a run root
  only while an open record names it. A draft awaiting a release still closes the
  record — that work is finished.
- **A described body is an artifact, never a payload field.** `change-described`
  names the artifact id and the title where one replaced it; the body is prose of
  unbounded size. The host is handed exactly the caller's bytes.
- **A listing's extra fields answer reads only inside `host::within_one_operation`.**
  An operation that lists a change request and then reads it opens one, as `publish::run`,
  `resume` and the `change` verbs do; outside one, `GitHub` reads the host every call.
  A held draft's republication lists before *and* after its push on purpose: the second
  listing is what sees a person lift or close the draft while the push ran.
- **A title on `describe_change` is a `Subject`, held to the `commit-msg` hook
  through the session's worktree** — the same `publish::hold_to_repository_policy`
  a publication asks. A worktree that is not a git checkout (a supplied `Vcs`'s) has
  no hook to ask and is asked nothing, which is the same rule the testing providers
  publish a requested title under.

## A change request's review feedback, read and answered on the host

`review.rs` is `review_comments` and `reply_to_comment` (`onevcs change comments|reply`),
addressed by session or by URL; `review/github.rs` is the GitHub transport. The
amendment in `docs/contract.md` is the surface, and two consumers restate it. Five
things are easy to undo.

- **`ours` comes from the reply marker and nothing else** — never the author,
  `authorAssociation` or `viewerDidAuthor`, because the reviewer and the replying
  credential are often one login. `parse_marker` is the one place it is decided;
  `onevcs-testing` keeps its own copy, held to this one by its review journey.
- **No conditional request decides what changed.** The GitHub marker is what the read
  saw — a digest of each comment's `updatedAt`/`lastEditedAt` and each thread's flags —
  and is opaque: each transport reads only its own, and refuses another's by name.
- **The idempotency read and the post are one turn under one lock**, keyed on the
  canonical URL and the key, so a session-named and a URL-named call of one change
  request take the same lock. `verified_absent` skips the read, never the lock.
- **A reply's route is read out of the node id** (`node_id::decode`), which is what
  makes a `verified_absent` reply one request; GitHub's replies route answers only a
  thread's first comment, so a call that read posts against that comment.
- **The fake host is served from the journey's process.** `fixtures/gh` hands the
  GraphQL read and the two reply routes to `tests/e2e/review_host.rs`, which mints
  GitHub's own ids (the first of each kind is the id `spike-review-loop` recorded) and
  refuses any query but the one `review/github.rs` sends. Change the query, change the
  fake's list of what it must ask for.

## Where a stack of drafts stands, and the moves that keep it true to the host

`standings.rs` is `change_standings`, `review_standings`, `retarget_change` and
`reopen_change` (`onevcs change standings|retarget|reopen`); `standings/github.rs` is the
GitHub transport. The amendment in `docs/contract.md` is the surface, and its consumers
restate it. Seven things are easy to undo.

- **One query per 50, and each base's required set is read once per call.** The first
  query of a call reads the repository's declarations (rulesets with their ref
  conditions, classic rules with their patterns); `standings::github::Required` derives
  each distinct base's set from them once and remembers it for later batches. A rule's
  pattern is matched as GitHub's `File.fnmatch` reads it (`standings/github/pattern.rs`);
  one that matcher cannot evaluate makes the set `Declared::Unknown`, never a non-match. No alias
  reads its base's rules — `drafts_sharing_a_base_read_its_required_set_once_per_call_across_batches`
  counts the query text — and a `required_checks_on` call added here breaks the
  one-query journey and the measured cost. The fake charges by GitHub's published rule over the
  query text (`standings_host.rs`'s `cost_of`), so a query that grows a connection is
  charged for it there too — re-check the measured figures (1 a query of up to 50; 6
  over ten and 3 over five with reviews) after changing one.
- **The verdict is the watch's, through one function.** `publish::checks_verdict` is
  what a standing is classified by and what `settle_ready` decides through. A second
  classifier in this crate is the drift the criterion forbids; `onevcs-testing` keeps a
  mirror, and the verdict journey reads every rollup through it too and fails on a
  difference.
- **A landing found on the host is a late merge recorded.** `release::reconcile_landing`
  writes it, on `LandingStream::Opened` where a stream here opened the change request and
  on `Own` — the change request's own stream, labelled with the identity, the record
  naming the branch — otherwise. That label and that field are what make the landing
  tiers read it as the branch's; drop either and `landing_status` answers from content.
  A landing at the same commit already recorded is not written again.
- **What a read saw of each head is kept** under `$ONEVCS_HOME/change-heads/`, because a
  publication with `defer_checks` asks the host nothing and reads its draft's head branch
  from this host's newest record (that file or a `change-opened`). No record is
  `Error::UnrecordedChangeHead`, its own kind by the manager's ruling. Its boundary check
  reads the visibility this host last recorded (`guard_publication_unasked`) rather than
  probing — the one write that does, and only because it may make no call at all.
- **Retarget and reopen read the standing before and after they write**, and refuse a
  draft state that changed: the write's answer is not trusted to say so. A base's
  existence is asked of the origin through the publication checkout, never of the host.
- **The restoring push is inside `preserve`'s `--no-verify` exception**
  (`git::restore_remote_branch`), leased on the branch not existing, and
  `remove_restored_base` deletes only a base a `change-reopened` on that change
  request's own stream names.
- **`close_change` deletes through `retire::discard_closed_head`, never a deletion of its
  own**: it is `reclaim --discard` (same census, compare-and-delete, lease, slot return
  and `branch-retired` record) with one more admitted keep reason, the change request
  being closed (`Ask::closing`). A dry run decides every refusal before the comment is
  posted. A draft a person opened classifies as unmerged work, so only a draft this
  host's publication opened exercises the admission — the journey for it is the one
  that fails without it.

The fake host answers the standings query and the two `PATCH` routes from
`review_host.rs` (`standings_host.rs`), out of the same `pr-<n>.env` records
`fixtures/gh` keeps, and both write `gh-state/ledger.ndjson` — the call ledger a journey
slices around one call to assert it made exactly the calls it should.

## A branch outlives its session, so a retried session says who continued it

`workspace::Record::retried_by` names the session that continued this one's branch,
written onto the *older* record when the newer one opens (`workspace::supersede`).
Everything that answers what became of a session or a branch — `status` in each of
its four spellings, `release status`, and `recoverable` — follows that chain to its
newest record before it decides anything, and a superseded session's clone is
reported as holding the branch and excluded from judging it.

Three things are load-bearing. A link is refused where it is **written**
(`workspace::followable`, called from `save`) if its target is missing, belongs to
another identity, or closes a cycle. A chain that is nevertheless unfollowable
answers `unknown` and says why — never the last record that still read, and never a
decided `no`, because a wrong `no` here is a paste-ready publication of work the base
already carries. And the record keeps the keys this build has no opinion on across
that rewrite (`remainder.rs`), because recording a retry is a read-modify-write of a
document a newer `onevcs` may have written.

**Every write of a record that exists goes through `workspace::update`**, which takes
the session's own lock, re-reads, applies the writer's change, and saves; an opening's
first write is `workspace::create`, and `save` is private to both. A writer that saved
the copy it read earlier — a census, a close mid hand-back, a publication after its
merge path — erased a link a concurrent retry wrote (onevcs#263).
`tests/e2e/record_writes.rs` opens that retry from a git hook *inside* each step, so the
race is arranged rather than waited for. The closure must not write the same record:
the lock is a file lock, and this process's second take of it waits on its first.

## Three verbs land a branch, and provenance is what chooses between them

`publish` takes a session token; `recover` and `publish-branch` take a branch name
and are **one path** (`branch.rs`), because a second locate, clone, or base-merge
beside it is drift nothing would catch. What separates them is provenance and
nothing else: `recover` requires an unattested incomplete marker and writes the
attestation that clears it, `publish-branch` requires that there is none.
`integrate` stays the local-only merge train and routes to `publish-branch` rather
than re-verifying a branch itself; what verifies a train is the `pre-push` hook at
the push that publishes the advanced base.

**Which identities the train takes is the resolved publication policy's answer,
and the registry records nothing about it.** An identity is its origin and its
gate. It used to carry a `workflow` and a `repo_type` too, inferred at registration
from whether the origin had a host and settable by nothing afterwards — so every
hosted origin was `team`/`remote` for ever, the train refused all of them on those
fields while every other verb routed on the rules file, and a repository whose
rules said `local-direct` was refused the one verb documented for that condition.
Now the train is allowed exactly when the resolved `publication` is `local-direct`,
the merge-path coverage verdict asks the same policy whether a change request will
ever exist for the host to check, `recover`'s handoff names the train for exactly the
identities the train takes, and the review requirement is the rules file's
`approvals`. A registry a previous build wrote still carries the two keys, and that
is registry version 6's whole reason: `store::migrate` reads a 2–5 document past
them, drops exactly those two from each identity, keeps every other unknown key,
and rewrites the document on that first read — `tests/golden/registry-v5.json` and
`registry-v6.json` are the before and after, held byte for byte by `registry.rs`.
They are spent rather than unknown, which is why the remainder mechanism is not
what handles them. Do not bring an inference back: a rule matching `host` and `owner` is the organisation's
default and one adding `name` is the per-repository override, which is all the
configuration this needs.

Which means **a refusal on this path is the guidance surface**: each one names the
command with its exact arguments, or the rules-file entry, that resolves it. A
refusal that only diagnoses leaves an agent to invent a way forward, and what it
invents is `git push` plus `gh pr create` — the thing this crate exists to make
unnecessary.

**Syncing a branch has two shapes, and its record decides which** (`publish::reconcile`,
used by all three verbs). Ordinarily the base is merged into the branch. A branch stacked
on the change below it belongs on the root once that change lands, so it replays only its
own commits there and retargets — merging instead would replay the change below against
whatever the base holds of it.

**A branch with no `Change-Base` trailer lands onto the base its session recorded**
(`branch::prepare`, through `vcs::recorded_base`), where the clone can still name it, and
onto the root otherwise — the same base `recoverable` and `status` judge it against. A
closed session's child of a stack base carries no trailer, and landing it onto the root
opened its change request against `main` with its parents' work as its own diff.

**What makes a publication stacked is its record, never its content.** A branch carrying
the change below it reads exactly like a branch that wrote those commits itself, so a
stack inferred from content rewrites branches nobody stacked. Recorded stack state that
cannot be read is refused, naming what restores it: publishing around it would answer
"no stack" from a value nothing could read, which is the merge all of this avoids.

**A name in two checkouts is two copies, and they are compared rather than ordered**
(`branch::locate`). `workspace::checkouts_of` is a search order, not a preference: one
copy has to carry all the others or the landing is refused, because publishing the first
tier that has the name publishes a stale copy. Every copy is in that comparison,
including one whose content the base already carries — its *content* is spent, but its
commit is a commit like the rest, and one nothing descends from is a divergence whatever
became of what it held. Only where every copy is spent is nothing compared: the answer is
that there is nothing to publish, from the first in search order. Whichever way it goes,
the answer names every checkout holding the name — a stale selection and a current one
read identically otherwise.

**And the refusal says how the two copies differ.** A refusal is terminal for an
unattended run, so one that only says the copies disagree leaves a person diffing
checkouts by hand. `branch::diverged` names, per copy, its checkout, tip, parent,
subject, tree, and commit date; says whether the pair is amend-shaped (one parent and
one subject over two trees) or two separate commits; and prints the fetch and the diff
between the two commits. Each commit is read out of the checkout that holds it, so the
answer never depends on one checkout being able to see the other's objects. What it must
not do is choose: publishing either copy loses the other.

**A copy nothing descends from is refused rather than superseded.** Selecting it would
guess that a rewrite supersedes what it rewrote. The workflow that reaches this — a
replay from where `sync_change_base` sends an operator — is recorded as a journey rather
than described here.

**…except a copy that adds only clean merges of base commits** (onevcs#438). A
continuation merges a moved base at open, and when it stops there while the work goes on
in another copy, the copy it leaves holds nothing that copy and the base lack.
`branch::only_clean_base_merges` is the one test — asked by `locate` and by `opened_at`
against origin's copy, so the two cannot disagree — and it verifies every such commit's
parents *and* its tree against `merge-tree`'s clean merge, because a merge carrying a
resolution is work. Two things are easy to undo: the passed-over tip is written to
`refs/onevcs/passed-over/<branch>/<commit>` in the publication checkout *before* it is
passed over, or a reclaimed run clone takes it; and `locate` judges each passed-over copy
in its own checkout borrowing the chosen copy's objects, with that checkout's own view of
the base beside the publication checkout's — two run clones never see each other's
commits, and a clone can have merged a base commit the publication checkout never fetched.

**A verified change request is resumed, not verified again** (`verified.rs`). Once a
publication's push is accepted and its change request is open, `publish::record_boundary` writes the boundary under
`$ONEVCS_HOME/verified/`, and `publish-branch` asks `publish_branch::resumable` before
`branch::prepare` cuts anything. Four things are easy to undo. **Every way to fail to
resume is `None`, never a refusal**: the whole path then makes every refusal it always
made, so asking first moves none. **Whatever verification reads goes into
`verified::inputs`** — a new environment variable handed to the hook, or a new place
hooks come from, belongs there in the same change, or a re-entry resumes a tree nothing
verified under it. And **the resumed path is `land_opened_change`, the tail a first
publication runs**, so its outcomes and events cannot drift; a resumed landing is
recorded by ref (`publish::Built::Resumed`), because its repository is the operator's own
checkout. Its stream may be fresh, so it emits `publication-resumed` (`branch`, `head`,
`base`, `change_url`) before `change-opened`, whose payload stays a first publication's:
without it nothing resolves its URL or landing commit to work (onevcs#318). And **what an
early lift awaits outlives the publication that lifted** (`Boundary::awaiting`): written
before the lift, carried over by `record_boundary` and spared by `verified::invalidate`,
because the complete path and a republished session adopt the same ready change at the same
head, where the host still counts the draft's skips as passed (onevcs#862). `tests/e2e/resumption.rs` holds each component to forcing the whole path — except a
moved base, which `base_merge::decide` judges over the verified head, so an unchanged
head the host would merge as it stands is resumed rather than re-pushed (onevcs#371).

**A push that landed before its change request did is not pushed again.** A host read
failing after the push ends `pushed-unverified`, and onepipeline answers that by
publishing the same session again. That publication skips the push, the gate included,
only where `verified::Pushed` matches the tip, base commit and `inputs` exactly and origin
still has the tip; anything it cannot read means it pushes. Without this, each re-read ran
the gate again and recorded a second `push` for one head (`tests/e2e/republication.rs`).

## …and one verb lands nothing, which is the whole of what it is

`preserve.rs` is `onevcs preserve`, and it is the only verb here that reaches a remote
without publishing anything. It puts an unpublished branch on its identity's origin
under its own name so that the work outlives the host, and a shutdown is what reaches
for it. Six things are easy to undo.

- **Every absence in it is load-bearing.** No change request, no merge path, no base
  touched, nothing forced, no provenance marker cleared and no attestation written — a
  branch carrying an unattested incomplete marker is preserved exactly as it stands and
  still needs `recover`. `tests/e2e/preserve.rs` proves each absence by first proving
  the thing it claims did not happen would have: the substituted host records every
  call it is asked for, and the `pre-push` hook is shown refusing an ordinary push of
  the same branch.
- **`git::push_preserving` is the one push in this crate that passes `--no-verify`**,
  and the reason is written where the flag is: the hook is a gate, and the branch a
  shutdown exists to save is the one a worker was interrupted in the middle of, whose
  tree does not pass it. Running it would refuse the very branch and block for the
  length of that repository's whole gate on a host that is going away. A stack base
  (below) is pushed through the same function, for its own reason, and so stays inside
  that one exception rather than becoming a second.
- **`branch-preserved` is not `push`.** The one producer of `push` is a publication, so
  a reader counting pushes to find publications must never meet a preservation. Its
  stream is the branch's own session's where a record names one and `preserve-<slug>`
  otherwise, which `status::relevant_streams` reads under the same spelling.
- **Its payload is five fields whichever outcome it carries, and `outcome` is the whole
  of what a reader routes on.** Deliberately against the house rule for a reported
  document, where a field holding nothing is omitted: `remote` is written as `null` for
  `no-remote` and the commit is read *before* the origin is looked for, so a record of
  a branch nothing outside this host carries still names the commit that is at risk. A
  reader inferring the outcome from a missing key would report a payload it merely
  failed to understand as a branch that is nowhere, so `status` matches the three words
  `preserve.rs` spells once (`PUSHED`, `ALREADY_ON_ORIGIN`, `NO_REMOTE`) and records an
  origin for exactly the two that reached one.
- **A sealed attempt blocks it by its commits, never by its branch name.** Only the open,
  unsuperseded holder refuses by name; every other unreleased attempt refuses where the
  pinned head reaches a commit it made (`sealed::refuse_unreleased_commits`). Those are
  recorded at close (`sealed_commits`), because a later attempt overwrites the bundle. A
  record without them is judged by elimination: unknown is never "not carried".
- **A preserving push updates the pushing repository's own `origin/<branch>`**, which
  is what `git::unpublished_branches` measures a branch against — so `vcs::collect`
  lists the union of that answer with the branches this host's own records say it
  preserved, or a branch would vanish from `recoverable` the moment it was preserved.
  The other readers of that question — `close`, `reclaim`, and the sweep's retention
  rule — are deliberately untouched: they ask whether letting a clone go would lose
  work, and a branch the origin carries loses none.

**A branch name read twice is the released privacy race.** Anything added on a path
that reaches a remote takes the commit `pinned_head` (or its stack-base or `preserve`
equivalent) already read, never the branch again — and a window the test suite cannot
wait for is arranged with `tests/e2e/racing.rs`, which commits at a named git call. The
extras diagnostic of `publish::delivered_before` is stderr only on purpose: a consumer
derives the extra commits from the branch and the merged head, not from an event.

`recoverable` is the report `recover` and `publish-branch` are reached from, so
the command it prints per row is one of them, by path (`--repo`) rather than by
cwd. The train is deliberately not what it names, even for finished work:
`integrate` reads its candidates out of the publication checkout alone and refuses
every identity whose rules do not publish `local-direct`, so it lands none of the
branches this report is most often read about — the ones a run left in its own
clone.

## One verb writes over a branch's history, and only under the caller's lease

`replace_branch.rs` is `onevcs replace-branch`. Four things are easy to undo.

- **A base branch is asked about twice**, of the checkout's record and of the origin's own
  `HEAD` (`git::bases_now`): they part when a default branch is renamed, and
  `git::default_branch` alone answers from the record. A registered base the origin no
  longer has refuses the verb: the clone still tracks it, so the boundary check and the
  hook would compare with a branch that is gone.
- **The push is made from a clone with the rewritten commit checked out**, never from the
  checkout holding it: a `pre-push` gate judges the tree it stands in.
- **The destination and the hook are the publication checkout's**, never those of the
  checkout or session holding the commit, whose origin may be another repository's: the
  base and visibility checks were made of the former.
- **A failed lease is told from every other refusal by where the origin has the branch**,
  asked again after the push, never by what git or the hook wrote.

## A stack base is the other branch that reaches a remote unpublished

`stack_base.rs` is `onevcs stack-base` and `assemble_stack_base`: a branch cut from a
root carrying a merge of several parents, which a change depending on several unlanded
changes is drafted against. Three plan nodes restate its shapes, so none of them is
this crate's to rename alone. Five things are easy to undo.

- **Every move is forward, and every merge is a merge commit.** `--no-ff` always, the
  root merged before the parents, a parent already contained never merged again, and
  the push never forced. Children drafted against the base merge it forward, which
  stops being true the first time its history is rewritten.
- **The open does not merge the root; this module does** (`workspace::BaseMerge::Leave`).
  Every merge a stack base carries has a `Stack-Base` trailer, and the open's own
  continuation merge would be the one commit without one.
- **Every origin head is read in the execution checkout, never in the session's
  clone.** A clone's remote-tracking refs begin as its lender's *local* branches, so
  reading there made a copy this host merely held look like the origin's — and an
  assembly that was creating the branch answered `advanced`.
- **A failed call puts the branch back before the close hands it over.** Otherwise a
  merge the boundary refused becomes the held copy every later call continues, and is
  refused forever. A conflict is not a failure: its session is left open over it, and a
  session holding a staged, uncommitted resolution is left open too.
- **A stack base is its name, never a shape of history or a host's record**
  (`stack_base::is_stack_base`: a `stack-base` segment followed by a plan and a node,
  and `stack-base` refuses any other `--branch`). Its trailers name its parents, read
  off its first-parent line (`provenance::stack_parents`), and decide nothing else: a
  change cut from a stack base inherits every one of them and one cut at its head shares
  its head, and both are ordinary work. A record of the assembly is no better — a host
  that never saw it assembled has none, and listed the base as unpublished work.
  `recoverable` drops a stack base in both reports; `status` reports `branch.stack_base`
  and no landing verb. Every other branch is judged, by both, against the base the
  session that cut it recorded (`vcs::session_base`, the root where none did) — a held
  copy of that base counts beside the origin's refs for that branch alone
  (`unpublished_branches_among`'s `based_on`) — so a child at a stack base's head holds
  nothing beyond its base, and a blanket "every stack base is a base" would judge a
  branch against a base nobody cut it on. Retirement keeps it as `unmerged-unique-commits` with no change, because
  `KeepReason` is a closed public enum and that is already the true reason.

## The repository's own merge path is the only verifier

Nothing here runs a verification tier of its own, and the rules file names none.
For an identity whose rules publish through a change request the verifier is the
host's required checks; for one ruled `local-direct` it is the `pre-push` hook git
runs at the publishing push. Four things follow, and each is easy to undo by
accident.

- **This crate hands the merge path what it needs and keeps what it wrote, and does
  nothing else about verification.** `merge_path::comparison_env` exports the remote
  and base every judging process resolves — a hook left to find its own resolves the
  repository default, which for a stacked change is not the base being published
  onto — and `merge_path::preserve_log` keeps a push's output where it outlives the
  tree it was built in.
- **A `push` event is a verdict.** `accepted` is what the merge path ruled and the
  artifact is what the hook wrote, for every publishing push whatever the outcome.
  `status` reads its `merge_path` section off that event and nothing else.
- **`recover` refuses to attest a branch nothing verified**, asking
  `store::merge_path_coverage` — the same question `onevcs register` warns on and
  `onevcs repos --audit-gates` reports. Those three must keep one answer, and the
  answer is decided from the resolved publication policy: with no hook, a
  `local-direct` identity is covered by nothing and a change-request one by the
  host's required checks — where there is a host at all.
- **The audit names each required check per identity, read from the host.** Which
  checks a repository requires is a setting on that repository, and a consumer that
  kept its own copy of the list paid a full gate every time a sibling renamed a
  check. `RemoteHost::required_checks_on(base)` is the read — an approved amendment
  in `docs/contract.md`, defaulted to `NotImplemented` like the other additive seam
  methods — and `GitHub` answers it from **both** protection sources: the rulesets,
  whose refusal is the whole read's, and classic branch protection, whose refusal is
  recorded in the answer's `unconsulted` map beside what the rulesets did say. Five
  renderings, never collapsed: the names from both sources; `none required` only
  when both were read and both name nothing; the names marked `incomplete` with the
  unconsulted source; `unknown` when what answered names nothing and a source did not
  answer; and `unreadable —` with the host's refusal. "This source found nothing" and
  "this merge path requires nothing" are opposite facts, and a consumer that read the
  first as the second would stop waiting on a check that is still coming.

## Every change request is a draft while its checks run

What is easy to undo is how `publish.rs` holds the lifecycle's rules.

- **One `Watcher` carries the whole watch** — the draft's phase, the one after an early
  lift, a ready change's, and `change-auto`'s merge — so one bound covers it, each check
  transition is reported once (keyed on status, conclusion *and* the run's start, since a
  re-run can complete exactly as the skipped run had), and `checks-settled` is recorded
  once. Readings and logs are remembered per **execution** (`host::Execution`: the
  details URL with the name, the name alone where the host gave no URL), never per name,
  and the standings follow reads its history the same way: two runs sharing names on one
  commit otherwise overwrote each other every poll, re-reporting and re-downloading all
  of them. A settled execution's log is fetched on its transition only, so once, and a
  refused fetch is not repeated while its reading stands (`tests/e2e/check_executions.rs`).
- **`policy::GreenDraft` is the one statement of the table**, asked by the publication
  and by `rules check`; a second `match` on publication and approvals would drift.
- **Every phase reads what is required from the host's declaration** (`Watcher::declared`,
  asked once per watch), never from the rollup's own `required` alone: a context branch
  protection requires and that has not started is absent from the rollup, so a watch that
  read the marking journalled `passed` before the gate existed. Only `Declared::Nothing` —
  the host's *complete* answer — settles an empty set; an unreadable declaration falls back
  to the marking, never settles on nothing, and a green read that way records
  `requirement.read_from: host-marking`. `onevcs-testing` mirrors this, its host's
  auto-merge included.
- **A post-lift run is told from a draft-era one by its `started_at`** (`ran_after_the_lift`),
  never by what it concluded: a re-run on `ready_for_review` can conclude `skipped` just as
  the draft's run did, and never by its status either. A check — running or settled — with
  the draft's start or none is the draft's: the safe side. `onevcs-testing` mirrors the rule, so a seeded re-run needs a start of its own.
- **An early lift, and the after-lift "did not re-run" ending, need nothing running on the
  head** (`Watcher::still_running`, the one helper both ask): no reported check, required
  or not, incomplete; then — only where none is, past the window — `head_activity`, whose
  non-empty answer is reused for `gh::head_activity_reuse` (ten polls) and whose `Err` or
  other-commit answer is no answer. A required aggregate gated by `needs:` is absent while
  its prerequisites run, which is exactly what a draft-skipped check looks like; this is
  the only thing telling the two apart.
- **A skipped required check is satisfied, as the host counts it, and nothing here asks why it
  was skipped** (the user's ruling, onevcs#831). `Watcher::awaiting_a_run` is the one
  exception, asked wherever a skip is read — the draft's settle, the early lift, the settle
  after it, and the elapsed wait's arming: a check whose workflow runs on `ready_for_review`,
  or whose triggers cannot be read, awaits the run a lift starts. It is decided per
  workflow (`Watcher::replaced`), never per name: another workflow's run of the same name is
  no answer. Do not add a second classifier of skips. It asks the host at every poll and `GitHub::fixed` answers the repeats,
  a refusal included, which is what holds the request budget.
- **`drafts: {disabled: true}` is the pre-lifecycle path kept whole**, and it is how a
  journey reaches a merge the host holds past the watch (`AUTOMATED_READY` in
  `tests/e2e/host.rs`) — a draft whose checks never settle is never armed at all.
- **Every wait asks the caller's cancellation, in slices.** `Watcher::pause` and
  `queue::turn` sleep at most `CANCELLATION_GRAIN` between askings, so a cancellation
  lands within a second whatever `ONEVCS_CHECKS_POLL_SECONDS` is. A new loop that sleeps
  goes through `pause_unless_cancelled`, or `publish_with_cancellation` stops being
  true for it. The publishing push is the one git command it stops
  (`publish::publishing_push`, through `git::push_replacing`'s `stop`): its tree — git,
  the hook and the hook's descendants — is killed and reaped (`git::Tree`: the process
  group on Unix; on Windows a job object git is launched *suspended* into, so nothing it
  starts is ever outside it, and a push that cannot be contained is refused unrun), and
  origin is then asked whether the update landed first, because a landing is reported,
  never claimed prevented. A tree whose end cannot be confirmed is `Ended::StoppedUnconfirmed`
  and is said so, never reported as stopped whole. The journeys are Unix-only like
  `world.rs`; the Windows teardown is compiled, not journey-verified.
- **The armed merge's watch also ends on a conflict the host confirms.** It asks
  `mergeability` after `merged_at`, so a landed change is never reported as a conflict,
  and `Unknown` or a host without the method is "not yet". `unverified` passes
  `SyncConflict` and `Cancelled` through untouched; folding either into
  `PushedUnverified` would send a router the wrong way.

## A publication waits out a host that did not answer, inside its watch's bound

`patience.rs` is the `RemoteHost` (`Patient`) a publication asks after its push
(onevcs#229, the contract's section of that name). Four things are easy to undo.

- **It waits on `gh::Unanswered` and nothing else.** A rate limit until the reset the host
  named, a `5xx` or no response on a doubling backoff — all inside the watch's bound,
  counted from the push. Every other answer, a refusal included, passes through: a wait
  on a refusal is a publication that never ends. `gh::invoke` classifies what `gh` wrote
  (a GraphQL refusal's reset is read from `gh api rate_limit`, which costs nothing), and
  `GitHub::rest` reads the status and headers of `gh api --include`.
- **A write is sent again only where it cannot land twice.** A rate-limited write did
  nothing; otherwise opening the change request asks the host's listing first and the
  merge asks `merged_at` first. A new write method added to the trait decides this in
  `Patient` too, or it inherits a retry it may not survive.
- **The reads after the push are REST**: the listing, the change request by number, the
  check runs and commit statuses on its head, and the user. What blocks the merge comes
  from `required_checks_on`, read once per operation (`GitHub::required_by`) for the
  watch's declaration and every reading alike. The merge, the lift, the closures read,
  `mergedAt` and `autoMergeAllowed` stay GraphQL, and their rate limits are waited out
  the same way. In the stand-in, a *reading* of the checks is a `check-runs?per_page`
  call, and everything that moves "after the n-th reading" counts those.
- **A repeated REST read inside one operation is conditional** (`GitHub::rest`): it sends
  the last answer's `ETag` as `If-None-Match`, and a `304` — which GitHub does not count
  against the allowance — is answered with the kept answer, so an unchanged poll costs
  nothing. Kept per operation like `Listed`; an answer without an `ETag` is read in full.
  The stand-in sends `ETag`s only in a world with `gh-state/etags` and lists every REST
  answer in `conditional.log`; the budget `check-watch-hour-host-requests` is read off it.
  The journey that writes that record runs as its own tier, `onevcs-check-watch`
  (`check-watch-tier`).
- **The landing command a `pushed-unverified` reason names is `onevcs status`'s**
  (`status::next_without_the_host`), decided again after the branch is handed back
  (`publish::relanded`): a `recover` that pushed has attested the copy it hands back, so
  `recover` refuses it then and `publish-branch` lands it.

## A publication observes, captures, and does not settle early

- **Polling is driven by `context.effective`, and by nothing else.** What a policy
  *calls* its verification never decides what a publication observes: a field read
  here for that once left the host's required checks observed for no repository at
  all.
- **Every capture is best effort where the thing it records has already happened.**
  `record_push`, `report_conflict`, and `record_landing` warn on stderr and carry
  on. A `?` in any of them turns a push git accepted, or a merge the host performed,
  into a publication that failed — and sends somebody to land work that is landed.
- **A conflict's paths and hunks exist only before the abort**, so `git::conflict_in`
  takes both in the same pass that decides it *was* a conflict, and reads them
  NUL-delimited: git quotes a pathname carrying a newline or a quote in its default
  listing, and a reader that unquoted nothing would name a file nobody has.

## Every landing says which GitHub issues it closes

The amendment in `docs/contract.md` is the whole statement of `closes`. What it does not
say is how its one promise about cost is kept: reading closures may never add a request,
and the proof is the call logs recorded on the code before the field existed
(`tests/fixtures/gh-call-baselines/`, held by `tests/e2e/call_baseline.rs`). A journey
failing against one has found a new request; re-record a baseline only on behaviour that
has not moved, never to absorb one.

## The subject policy is the repository's, and this crate holds none

`publish::subject_for` composes the subject a publication lands under — an explicit
`--title`, otherwise the most significant commit subject on the branch — and then
puts it to the target repository's own `commit-msg` hook through
`git::message_policy`. A rejection refuses the publication and hands back what the
hook wrote; a repository with no executable `commit-msg` hook is asked nothing and
told nothing.

Three things about that are deliberate and easy to undo by accident.

- **No conventional-commit knowledge lives here, and none may.** Which types cut a
  release is a fact about the repository, stated in its own hook. A type list, a
  subject grammar, or a "does this parse as conventional" check added to this crate
  would be `onevcs` acquiring a policy — and a check that a title *parses* is not
  the check anybody wants: `docs:` and `chore(deps):` parse, and in a repository
  where neither releases they merge green and reach no registry.
- **This is the only point where the check can happen at all.** A squash-merge
  subject comes from the change request's title, not from a commit anybody wrote
  locally, so no local hook ever sees it. Which is also why the hook is asked
  wherever the subject is *composed* — `subject_for` — rather than beside a `git
  commit`, and why `branch.rs`'s precondition and the publication ask through the
  one function.
- **A hook that could not run is not a hook that said yes.** `git::message_policy`
  answers `Unstated` only for a hook git itself would skip — absent, or not
  executable — and everything else is either a verdict or an `Err`. A rejection is
  `Error::GateFailed` (exit 1, the repository turned the subject down); a hook that
  could not be executed is `Error::Invalid` (exit 2, nobody answered). Discovery is
  `git::hooks_dir`, so `core.hooksPath` is honoured, and the bound is the
  hook-running one every other hook in `git.rs` runs under.

A repository states its policy by carrying the hook; one that carries none is left
exactly as it was. Nothing here needs a hook to exist anywhere for the crate to be
correct, and the absent-hook journey is what holds that.

## `status` and `import`, and the three things easy to undo

- **A landing is decided from the base's own history, never from content alone**
  (`landed.rs`, asked by `status`, by `vcs::collect`, by `sweep`'s retention rule, and
  by the `landing_status` library read, so no two of them can disagree about one
  branch). Four tiers, most certain first, and the answer names the one that
  decided it; the comparison of content is last and never answers `yes`. Three answers
  rather than two, because calling an undecidable landing `no` is what puts a
  paste-ready `publish-branch` under work the base already carries. What `status`
  adds over `recoverable` is the *exclusion reason*, stated with the tier that
  decided it. `landing_statuses` is that read for several references of one
  repository: read a new per-identity input once per batch (`status::Grounds`), not
  per reference, and never answer one spelling's resolution for another's — an alias
  and its identity key can select different checkouts. `several_landings_read_together_*`
  in `tests/e2e/library.rs` hold both by counting store loads and resolutions — an
  alias's through `ONEVCS_RESOLUTION_DIAGNOSTICS`, since it walks no path a mount sees.
- **A change request's URL resolves only through the event stream**, because nothing
  on a branch carries it: `status URL` cannot answer for a change something else
  opened, and widening that is a contract amendment.
- **`import` writes refs and nothing else** — into a scratch ref, judged there, then
  the destination's ref. A name the destination has *checked out* is refused rather
  than written, and a non-fast-forward is refused naming the commits that would go,
  because `--as` is the way through and only works once those are visible.
- **`status --json` is a versioned object whose bytes are checked in.** It declares
  `version`, an absent field is omitted rather than written as `null`, and the
  goldens under `tests/golden/` are compared byte for byte against the real CLI.
  Changing what the object carries means bumping `status::REPORT_VERSION` — which is
  the one place the number is stated — and re-making both goldens, named for that
  version, in the same change.

Both find a branch nobody named through `branch::locate`, which is the search the
two publishing verbs use.

## What a report answers about, and what a name already means

Preserved work goes missing through silence rather than through a search that
could not reach it, so what a report has withheld, what scope it answered under,
and what a name already means are each stated rather than left to be inferred.

- **A row is a command only when the branch is ready for it.** `recoverable` is read
  to be trusted without checking, so a branch a live session still holds withholds its
  command rather than annotating it — and so does one whose work reached the base,
  which only `--all` lists and which carries an empty `recover_command`. A branch
  nothing can decide about is listed rather than withheld, because it may be work
  nobody published; it keeps the argv and loses the label that reads as "paste this".
  Live is asked three ways — the process that opened
  the session, its run root's occupancy lease, and the branch-scoped lease a running
  `publish-branch` or `recover` holds under no session (`publishing.rs`, reported with a
  `null` token) — because each is the true one at a different time. That last lease is
  the `Landing`'s final field, so whatever a landing cleans up when it is dropped is
  done while the branch still reads as held. A net-negative branch is marked instead of withheld: stripping work
  may be exactly right, and this report does not decide. Both are measured against the
  base the branch would be published into, so this report and that publication cannot
  disagree about what it would land.
- **A scoped answer names its scope.** `recoverable` answers for one identity when it
  is run inside a registered checkout and for every identity when it is not — the
  directory decides — unless `--repo` names it (`docs/inferred-surface.md` records the
  flag). Unsaid, a scoped answer reads as the whole host's, so every rendering names it,
  and names which of the two decided it.
- **A branch pin that names something is continued, never cut fresh over it.** A name a
  repository of the identity carries *means* the work on it, and cutting a branch over
  it produces an empty second branch of that name which cannot even be handed back. So
  every repository the identity keeps branches in — the run clones included — and
  origin's own copy are asked before a name is treated as new. Which copy is continued
  is a comparison one has to win: one must carry the other or the session is refused,
  because taking either otherwise opens on a tree that drops the commits of the one
  passed over.
- **…which makes `base` the integration target and not the starting point.** For a
  continued branch it is only what the work is merged with and published into, through
  the same merge every landing syncs with; and a branch named as its own base is
  refused, because it would publish the branch into itself.
- **…and a pin an *open* session already holds is that session, resumed** — the same
  base, the same execution checkout, and a run root that is there and free. Closed is
  not one of them, because closing hands the branch back and means finished.
- **A conflict at a continuation's merge is the session's to resolve, and nothing may
  conclude it for it.** The merge is left in progress and `Session::conflict` says so,
  unless the request sets `refuse_conflicts`. Two halves hold it, and each is easy to drop:
  everything that would commit or land the tree refuses while `MERGE_HEAD` stands —
  asked of `MERGE_HEAD`, never only of the unmerged paths, because a fully staged merge
  has none and `git add -A && git commit` would still conclude it — and every teardown
  aborts it first with `git::abort_merge` rather than committing it.

## A recovery proof is keyed on what can move its answer, and on nothing else

`recovery_cache.rs` reuses git reads named wholly by full object ids. Its context key is
what such a read depends on; adding an input that cannot move the answer only retires
proofs on a busy host, where other sessions' fetches rewrite a checkout's refs every few
minutes. Three things are easy to undo.

- **Ordinary refs, pseudorefs, `packed-refs` and linked-worktree metadata are not keyed.**
  The refs a report does read are read afresh on every call (`native_refs`). Graph
  overlays are: `refs/replace` (loose or packed), `info/grafts` and `shallow` refuse,
  and alternates and every loose object and pack a proof read are held to its entry.
- **Configuration is an allowlist of key categories, matched by key name.** `http.*` and
  `receive.*` are admitted because a local object-id read is never a transport or the
  receiving end of a push. Never refuse on a substring of the whole listing: a branch's
  name is part of its tracking keys.
- **A context is computed by every process, warm or cold**, so its cost is the floor
  under every read — but every loose object keeps its full identity (inode, owner, size,
  mode), because an ancestor damaged in place keeps its name and inode while no proof
  names it. Each is stat'ed relative to its listed directory, and a worktree's
  `.gitattributes` files are read where a listing names one.

**What a proof is kept for is recorded by the work that used it** (`recovery_cache/uses.rs`,
and the pass in `recovery_cache/cleanup.rs`; the amendment in `docs/contract.md` states both).
Eight things are easy to undo.

- **A public read that stores answers opens `scope_for` with its reader, and stores only inside
  `begin`…`end`.** An answer made outside any work is not stored, since no record would name it:
  a new read of a branch that suddenly starts git on every call is missing its `begin`. Work begun
  inside other work is part of it, and work dropped without `end` is work an error ended.
- **Records are settled when the scope ends, never as each piece of work does**: only then is it
  known which entries an unfinished branch also used.
- **Work that moves a decision forward without deriving it still settles its record**
  (`serve_recorded`), or the old base's answers outlive every read that could drop them.
- **An answer the memo repeats is used again** (`git::memoized`'s `proof`), so a branch that shares
  one with the branch asked first names it too.
- **A finished branch's short answers stay in this process's memory**, which is what keeps a
  repeated `landing_status` of a landed branch from starting git (`tests/e2e/repeated_reads.rs`).
- **Every document of the cache starts with its version**, after a digest line in two kinds of
  `stores/`: the pass reads nothing else of one, and deletes what does not.
- **A file is in use only where a reuse says so on it** (`recovery_cache::used`). A read that
  relies on a file it does not open says so too, or a quiet host loses it after two weeks.
- **A pass is bounded by time as well as by files, and always gets somewhere**: how long 20,000
  deletions take is the disk's to say, and a pass its time ends before it has dealt with anything
  would leave every later one at the same place.

`tests/e2e/recovery_cleanup.rs` holds what is kept and removed; what the cache holds over moving
bases and what a close costs over a full one are budgets `tests/recovery-workload/recovery_cleanup.rs`
measures. `ONEVCS_CLEANUP_DIAGNOSTICS=<file>` is a pass's own account of itself.

`tests/e2e/labels.rs` drives ref churn, each overlay and the configuration categories
against uncached git; `tests/recovery-workload/churn.rs` holds the workload fixture's warm
read under a concurrent ref writer to the registered warm budgets.

Inside a context that admits reuse, the immutable reads a decision asks most are not
reused but answered in process (`native_objects.rs`), never stored, and byte for byte
as git prints them; any shape or answer git could word differently is still git's.
Six things are easy to undo.

- **An answer that would read much is not made in process.** Each reads fewer than
  `OBJECT_LIMIT` commits and trees this read has not read already; one that reaches it
  is left to the proofs and to git. On a real host's checkouts a count over a long
  history or a listing of two large trees made a warm read slower than 0.43.1's,
  which answered the same reads from proofs, and the workload fixture's small
  repositories never show it — `labels::a_read_that_would_walk_a_long_history_is_left_to_its_proof`
  is what does.

- **No store is read in process until every loose object in it is proved safe to
  read** (`recovery_cache::sound`). libgit2's inflate never returns from a loose
  object cut short, so one truncated ancestor hangs the read. Nothing in process reads
  a blob — the tree diff compares entries, and every named object's type is read off
  its header first — so a blob is proved by its header and everything else by
  inflating whole; the proof is remembered per listed object identity and bounded per
  read, and an unproved store goes to git and the proofs as before. Keep it that way:
  a read added here that opens a blob needs blobs proved whole, which on a real
  host's stores is hundreds of megabytes.
- **What only a content comparison reads stays out of what is answered in process.**
  These reads, and the proofs of a listing of changed paths or of whether any
  changed, are keyed by the context that compares no content, so the worktree's
  `.gitattributes` walk — every directory of the checkout, 200 ms on a real one — is
  paid only by the comparisons that still go through git (`merge-tree` and
  `--shortstat`). Keep those there: the small proof-cache journeys in
  `tests/e2e/labels.rs` observe reuse and invalidation through the proofs they store.
  An attribute can move a listing or `--quiet` only through a driver the configuration
  defines (`diff.<driver>.command` with `trustExitCode`, `textconv`, `diff.external`),
  and every such key refuses proofs by name;
  `labels::worktree_attributes_move_no_listing_and_a_configured_diff_driver_refuses_its_proof`
  holds both halves. Admit a `diff.*` key and that reasoning no longer holds.
  And `git::changed_paths` asks `--shortstat` only of a listing that could be
  incomplete — an empty one, or one whose pipe failed — since a listing that is text
  at all is the whole listing.
- **A landing told without a merge may only be told `yes`** (`native_objects::plainly_holds`,
  asked by `git::already_integrates`): a wrong `yes` calls unlanded work landed, and other verbs
  remove branches on that. Whatever it cannot establish is `merge-tree`'s, and
  `tests/e2e/plain_landings.rs` holds every `yes` to git's own merge, shape by shape. It exists
  because a finished branch's answers are not kept, so a read with no decision record would start
  a merge for each — as it still does where either side took a path away.
- **The commit graph is shared per identity within a read, keyed by the store a commit
  was read from.** A commit read from the checkout store every clone borrows answers
  for all of them; one read from a clone's own store answers for that clone only.
  Ancestry and a single unstale merge-base candidate are exact whatever the walk
  order; anything else goes to libgit2 and then git.
- **A journey that counts spawned git as its instrument counts an uncached read**
  (`GIT_NAMESPACE=` refuses proofs and in-process answers): with in-process answers a
  warm or cold read may spawn nothing, which proves nothing about which tier a branch
  reached.

**A repeated public read of an unmoved repository starts no git where it can be read in
process.** `landing_status`,
`landing_statuses` and `Git::session` read inside `recovery_cache::scope` and
`git::memoized`, so their ref, repository and default-branch reads come from the call's
own snapshot, and a local-path remote's HEAD is read from its files
(`native_refs::advertised_head`). A read naming a branch is respelled by the commit the
snapshot resolves it to (`native_refs::pinned`, and `already_integrates`'s merge), which
makes it a proof the next call reuses while the ref stays put and a fresh read once it
moves. Nothing ref-valued outlives a call, and a shape git could answer differently by
name — a bare tag, a reflog, a symmetric range, a format printing names, a remote that is
not a plain bare path — is left to git, so a network remote's HEAD is still an
`ls-remote` per call. `tests/e2e/repeated_reads.rs` counts the starts and moves each input
between two reads; `checkout_reads::an_in_process_landing_read_keeps_the_clone_it_read_until_it_completes`
races the in-process read against a close.

## A read opens the streams that can answer it, and no other

A host keeps every finished session's stream, so what a read costs must not follow how many
there are. Two indexes say which to open, and what a stream *says* is always taken from the
stream (`status::REMEMBERED`, `remembered.rs`). Six things are easy to undo.

- **`status/streams_index/kept.rs` is the branch index on disk, held in the process**, for
  landing reads and `session_holders`. It stands while the streams directory does, because
  a stream's first identity and branch never change. A stream that has not named both, or was
  read with a gap, is looked at again at every ask: an append moves no directory.
- **`status/addresses.rs` is for what a stream names later** — a change request, a landed
  commit, what it says in all — and for `status`, which reports every gap. Every ask holds
  every stream to all five parts of its `Stamp`, so "named nowhere" is only said after that.
- **A reader given too few streams answers wrongly and silently.** One that asks a new
  question of `&[Arc<Recorded>]` is given the streams that can answer it in `asked_about`,
  `streams_of` or `streams_of_identity`; a branch a read only learns on the way — a commit's,
  a host's word about a change request — is added by `hold_branch`, and for the host's before
  its landing is recorded.
- **Session records are only ever replaced by a rename** (`home::atomic_write`), which is why
  the directory's stamp stands for `workspace::all_shared`. Writing one in place breaks it.
- **`streams-stamps.json` stays at version 4 and `decisions/v1` as it is.** Engines running
  earlier builds share both, and raising either makes the two rebuild each other's at every
  read. What is new goes in a file of its own.
- **`status` asks GitHub once** (`host::in_one_read`, `standings::github::open_from`), and only
  where that one answer is whole; otherwise the REST reads answer as they always did.

`tests/history-workload` holds all of it: each answer against a state root with nothing kept,
after every write another process can make; what each read opens; the published 0.78.1 in turn
over one root; and two budgets. Its `Host::replaces` is how a journey swaps a stream for one
of the same size and time.

## A recovery read is answered from a record, and the record is rebuilt rather than trusted

`decisions.rs` is `$ONEVCS_HOME/decisions/v1/`: one file per branch and one `streams.json`
per identity, each written by an atomic rename, read by this crate alone. Deleting the
directory loses nothing but time. Five things are easy to undo.

- **Only a branch's own inputs and what the base gained re-derive it.** The base's tip is
  no key: it moves on every read and can only make an unlanded branch landed, so a read
  runs `decisions::gained` once per checkout (three git processes, however many commits or
  branches) and re-derives only the branches that names. A check that cannot be made
  (an unknown base commit, an unreadable stream) derives every branch it would cover.
- **A warm read takes no turn** (`checkout_reads::unturned`), so one busy checkout cannot
  stall the host's answer. Anything that must re-derive leaves that scope and waits, and a
  wait for an identity's `onevcs-reads.lock` names the repository on stderr.
- **The retirement class is recomputed every read**; only the derivation
  (`Listing::verdict`, tip-keyed) is kept, and a `consulted` one never is. A landed record is
  never re-derived, so a Full read keeps that branch's derivation under everything it read,
  the base's tip included (`verdict::Store::beside_the_record`).
- **The default detail is served too.** What only it shows is worked out from the row's two
  commits and kept in `decisions/shown-v1/` (`decisions/shown.rs`); why a branch stopped is
  said afresh. `Listing::origin` is the checkout's own base's digest, whatever base the branch
  is judged against, because that is what a later read compares it with.
- **A session-scoped read writes nothing**, because writing cost more than the read. The
  host read, a branch-filtered read, and `decisions::refresh` (close, publication,
  landing) write; refresh runs only where a host read has already started recording.
- **A read makes no request to a code host**: `git::local_only` makes `default_branch`
  answer from `origin/HEAD`, then `origin/main` or `origin/master`, and a checkout none of
  those answers reads `unknown` with its reason. Whether origin carries a branch (`settle_published`) is
  read in process from a bare origin on this filesystem; a network origin is not asked, so
  only this host's own push records can unlist its branch, and the record keeps
  `Listing::origin_tip` so a local origin moving re-derives it. A comparison that is refused reads
  `unknown` for that branch alone, its reason in `stopped_because`.

Every list that grows with paths, refs or commits goes over standard input, or is asked
without it: a whole-tree `diff --name-only` read and looked up in process, `rev-list --stdin`,
or `--no-merged` in batches of `NO_MERGED_BATCH`. Nothing else may put such a list on argv.

## A branch this crate *cuts* takes a prefix and a suffix; a pinned one takes neither

`branches.rs` is the host setting — `$ONEVCS_HOME/branches.yml`, one key, read the
way `workspaces.rs` reads its own file and resolved through the same
`Sourced { value, from }` — and the sanitizer that turns a caller's proposed name
into a ref. `SessionRequest::branch_name` is the proposal; `SessionRequest::branch`
is unchanged. Five things are easy to undo.

- **The two fields answer two questions, and the code asks about `branch` alone.**
  `branch` means *continue this if anything carries it, else cut it at exactly this
  name*, so the `continuation` read and `pool::place`'s `pinned` argument both ask
  `request.branch.is_some()` and must keep asking about that field only. A rendered
  name arriving as `branch` would silently continue somebody else's branch instead
  of taking a suffix, which is the whole reason there are two fields. A request
  naming both is refused before a token is minted.
- **The order is sanitize, then prefix, then suffix, and it is not interchangeable.**
  Sanitizing first means the prefix goes in front of a name git already accepts;
  validating the composition afterwards catches a prefix and a name that are each
  usable alone and are not together; suffixing last means the number lands on the
  whole prefixed name rather than inside it.
- **The suffix search is a listing, not a question per candidate.** `taken_names`
  reads every local branch of `checkouts_of` — the run clones included — plus
  origin's remote-tracking refs in the execution checkout, once, *after* the fetch
  `refresh` makes. A checkout git will not list contributes nothing, which is the
  same tolerance `continuation` takes from the same search. The derived
  `onevcs/<token>` default is deliberately **not** searched: it is that token's own,
  and asking would put a walk of every checkout in front of every session anybody
  opens.
- **Unset adds nothing, and that is a property to keep provable.** A host with no
  file, no `ONEVCS_BRANCH_PREFIX` and no flag cuts byte-for-byte the names it cut
  before the setting existed, and writes the `session-opened` payload it always
  wrote — the `branch_prefix` field is written only where one was applied.
  `tests/e2e/branches.rs` holds both halves.
- **The testing crate cuts at a proposal and approximates nothing else.** The
  prefix lives in a state root no provider has and the suffix is searched over
  checkouts and an origin no provider has, so `onevcs-testing` takes the proposed
  name as given and refuses one git would refuse, rather than carrying a second copy
  of the sanitizer. That is the same rule its own AGENTS.md states for a `fetch`.

## Tests are journeys, and the four unit tests say why they are not

Behaviour is a journey. `tests/contract.rs` holds the approved surface to the
contract text it is extracted from; everything else in `tests/e2e/` spawns the
compiled binary and drives it against real git. A path only an in-process test
could reach is a path to *delete*, not one to unit-test — which is also how the
95% coverage floor is met.

The `#[cfg(test)]` modules in `src/` are the exceptions to that, and each one is
there because what it holds is reachable no other way: a process's creation
identity (`workspace.rs`), a reader overlapping an atomic replace (`home.rs`),
Windows' verbatim paths crossing every git boundary, a captured command's
collector meeting its pipe empty at the instant the command exits, whether a
name is a ref name decided in process rather than by a subprocess, and whether a
fetch hands its checkout's turn back when git fails or is killed — which only a
process outliving the fetch, as a linking consumer's does, can see — and whether a
fetch survives a session's close or a push writing that checkout's remote-tracking
refs while it runs, an interleaving raced many times over rather than arranged — and every view
a reader's buffered reads can join together while a lender's retention keys are
added (`git.rs`),
the *type* side of the status report's serialized contract (`status.rs`), a
credential nested in an object reaching `Stream`'s own record call (`stream.rs`), and
threads of one process taking an identity's read turns while a sibling holds one,
and a teardown in another process arriving while one process's upgrade is waiting
(`checkout_reads.rs`) — the turns are private, no verb holds one across a wait on
another thread, and the second needs a process stopped mid-upgrade, so only the
lease API itself, re-running its own test binary as the other processes, can arrange
either — and a session read meeting a probe or a teardown of its checkout
(`workspace.rs`'s `probe_reads`), because no verb can be held while it probes, so the
probe is held through the lease API retirement, a slot's return and reclamation take,
and the read and the close beside it are the real ones —
`Stream` is private and no kind nests an object in its payload, so no verb can be
driven into writing one. Healing a torn record sits beside it on the same call, and
`lifecycle.rs` also drives that through `session close`. Labels said of one repository
inside another (`usage/operation.rs`) are there because no verb nests two today. A stopped
push's wait for its process group (`git.rs`'s `reaping`) is one more: macOS answers `EPERM` for a killed
group whose members are not yet reaped, and Linux has no spelling of that answer, so
the test answers for a real unreaped group as macOS does; the unreaped-member journey
in `publication_watch.rs` drives the bound through a publication on either. Reading
git's version (`git/local_fetch.rs`) is one more: whether a fetch from a path may be
answered in process turns on whether this host's git predates the geometric maintenance
strategy, and a journey runs on the one git its host has. The
collector's is the one that looks like a journey and cannot be: what it holds is
an *interleaving* — a reader taking a read that finds the pipe empty, and finding
its command already collected when it next looks — and on an idle host that window
is nanoseconds wide, so it is arranged rather than waited for.
`tests/e2e/inherited_pipes.rs` drives the same collector through the binary and
asserts on what a caller is shown, which is the half no injected pipe can prove.
The status one is the one to be careful with, because it looks like it belongs
outside: the report's types are deliberately private, so proving the checked-in
goldens read back as reports from `tests/` would mean making a dozen types public
for a test's benefit. Both halves read the same two files — the CLI's bytes there,
the type's round trip here — so neither can drift from the other.

The ref-name one is there for the opposite reason to the status one: there is no
verb that asks whether a name is a name, so nothing a journey can drive reaches
`git::is_valid_branch_name` on its own. What it holds is that the in-process fast
path is **narrower** than git — every name it accepts without asking, git accepts —
and the oracle it is held against is the real `git` on this host, which is why
substituting nothing is the point. A git whose grammar moves can then only make
this crate slower, never wrong. The fast path exists because reading a few hundred
session records used to validate a few hundred distinct names, and a filtered
`recoverable` would spend a process on each before opening a single checkout.

The proof cache's (`recovery_cache.rs`) holds that a git read which failed while an
object was missing is never stored, so it is asked again once the object is back.
A journey cannot hold that: which proof a report reads first after the object returns
decides whether a stored failure would ever be consulted, and an unrelated proof's
write retires the generation the failure was stored under. So it asks one read,
through the real `git::run` and real git, on both sides of the absence.

`history.rs`'s `checkout_state_agrees` holds `history::checkout_state` to agree with what
registration, `git::is_dirty` and `git::current_branch` answer for the same real checkout.
The read promises exactly that agreement, and those three are private — so only a test
inside the crate can ask both sides. What a consumer sees of the read is journeyed in
`tests/e2e/history.rs` and `tests/e2e/refused_home.rs`. Its `change_fetch_classification`
holds the many spellings of a refusal and an unreachable host that git prints and no
offline tier can cause; one refusal of each kind is journeyed through real git.

`tests/e2e/honesty.rs`, `tests/e2e/seam.rs`, and `tests/e2e/library.rs` are the
modules that do not spawn the binary, and the reason is the thing they test: the
library surface — `run_with`, and the typed entry points beside it — is reached by
supplying implementations, which the binary deliberately has no way to do, so a
journey about it can only be in-process. `honesty.rs` runs one publication and one
session journey twice — `Git` + `GitHub` against the providers in
`crates/onevcs-testing` — and holds the two event streams to each other. That
comparison is what keeps every consumer's suite honest, so a provider that stops
matching fails here rather than downstream. All three write `ONEVCS_HOME` and
friends into their own process, which is safe only because `cargo nextest` gives
each test its own process; `cargo test` would race them.

`tests/smoke/` is the exception to "no unit tests" being the whole story: it is a
second test binary, excluded from `just test` and `just gate` by name, that drives
both interfaces against **real** git, a real GitHub remote, and the real API. It is
in-process for the same reason the three modules above are — what it holds is the
interfaces, and `Vcs::preserve` and every direct `RemoteHost` call are reachable no
other way. `just smoke-real` runs it. It never skips and never substitutes `gh`: a
missing credential or a repository whose name does not end in `-smoke` is a loud
failure, because a smoke that can pass without talking to GitHub proves nothing.
One module there needs no credential and touches no scratch repository —
`tests/smoke/releases.rs`, which drives `scripts/release-probe.sh` against the
public registries this repository publishes to. It is in this binary because this
is the tier allowed to reach the network at all, and a check that quietly needed a
registry would stop `just check` being offline.

**A Linux host running this suite needs `fuse3`**, because journeys mount a
filesystem of their own: one to make a real removal fail, one to count the lookups a
repository's resolution makes, and one to be a state root that refuses and records every
request, which is how `refused_home.rs` sees a touch the registry's lenient loader would
swallow. `just bootstrap` provisions the package; without it
those journeys refuse rather than skip, since one that passed without building its
own premise would prove nothing.

`tests/e2e/world.rs` is the fixture, and almost everything built on it is Unix-only:
the program it installs as `gh` and the `pre-push` hooks the verification journeys
write are POSIX shell, and a fired timeout takes a process *group*, which has no
portable spelling. It compiles everywhere for `sealed.rs`, whose journeys run on the
Windows `cross` job: there `bin/gh.exe`, a launcher `rustc` builds from
`tests/e2e/programs/gh_launcher.rs`, runs the same script under Git for Windows'
`bash`, and the world turns `core.autocrlf` off. A module that moves onto Windows takes
that route rather than a second fixture.

`tests/e2e/inherited_pipes.rs` carries a fixture of its own rather than
`world.rs`'s, because it has to run where `world.rs` cannot. It holds one rule in
both directions: **a command's collected output begins and ends with that command**,
so a run must not wait on a pipe the command no longer owns, and a caller must never
be shown bytes an unrelated process put in that pipe afterwards. The second half is
the one that reads as harmless and is not — on the stream carrying a probe's answer,
one added line is not a stray byte, it is the loss of the version the probe wrote.
Three things about the module are the point rather than an implementation detail.
Its unrelated process — the one still owning the write end of a finished command's
pipe — is launched by the journey and never by the command under test, because a
descendant is killed by the very teardown it exists to outlive. Its stand-in `git`
and its script probe are one `std`-only program compiled by `rustc` at journey time
(`tests/e2e/programs/pipe_holder.rs`), because both have to be executable on every
host and a shell script is not; that stand-in runs the real git, on the same pipe.
And it is Linux and Windows only: taking a duplicate of another process's pipe is
`/proc/<pid>/fd/1` on one and `DuplicateHandle` on the other, and macOS offers an
unrelated process neither.

**A collection ends on the command's exit, and every wait under it waits on a
thing rather than on a clock.** Those are two rules and the second is the one that
gets dropped, because breaking it costs no test. `WouldBlock` on a non-blocking
pipe reports that nothing is readable *at this instant*, which is equally what a
command mid-write looks like — so the reader asks whether its command is over
*before* the read that answer decides, never after, and a build that asked
afterwards discarded whatever arrived in between. And a collection that sleeps a
fixed span between looks charges every captured command that granularity: a
reader waits on its pipe becoming readable, end of stream retires one at once, and
the run waits on a reader ending — which a child's exit brings about by closing
the write ends it owns — rather than on a tick. A build that polled at 10ms
instead ran a workload of 240 small git commands in 6.9s against 2.2s, and this
crate runs many per node.

**A fixture that selects a repository by `path:` must spell it the way the registry
holds it, which is not the way the fixture built it.** `policy::matches` compares a
rule's `path:` literally against the registered checkout, and that is
`canonicalize`'s answer — on Windows the verbatim `\\?\` namespace, which no plain
path equals. So ask the binary (`onevcs resolve` answers `publication_checkout`)
rather than composing the path. A fixture that composed one matched no repository on
Windows and only there, which is not how it reads: no release target existed, the
command refused before running anything, and the three probe-driven inherited-pipe
journeys waited out their whole bound and then blamed the stand-in for not
publishing a pipe nobody had asked it for. `just gate` runs on Linux, where the two
spellings are the same string, so this is another class of defect only `cross` sees
— and it is why `published` in that module takes the running command and refuses to
keep waiting on one that has already ended.

Two journeys go one step narrower and skip on Apple platforms: the ones about a path
listing this process cannot decode. Their premise is a filename that is not UTF-8,
and only a filesystem storing a name as the bytes it was handed will hold one — git
prints a repository's own path bytes, and `-z` turns off the quoting that would render
them as ASCII, so no listing can be made undecodable from a name that decodes. Apple's
filesystems enforce UTF-8 and refuse the name with `EILSEQ`. It is the fixture that is
unportable and not the behaviour, so those two carry `#[cfg_attr(target_vendor =
"apple", ignore = ...)]` — a skip nextest counts, rather than a test that passes
without having built its premise. `just gate` runs on Linux only, so this is a class of
defect only the `cross` job sees.

## The test binaries are run by tier projects that own no source

The `project.json` files under `tests/` — `onevcs-e2e`, `onevcs-scripts-e2e`,
`onevcs-contract`, `onevcs-release-pr`, `onevcs-lint-llm-diff`, `onevcs-live` — are
Nx projects with no crate of their own: each runs a nextest filterset (the `*-tier` variables in the
`justfile`) over this crate's existing test binaries, so a test belongs to a tier by
which binary and module it is in, never by where its project file sits. Three rules
follow:

- **A new `e2e` module whose subject is `scripts/`, `npm/` or `.github/` goes in
  `scripts-suites`**, or a change there will not rerun it — `onevcs-e2e`'s inputs do
  not name those paths. Journeys that run the real Nx or a compiler take an edge of their
  own instead, as `onevcs-graph` and `onevcs-coverage-script` do: `scripts-suites` reruns
  for every change under `crates/`. One that reads a new file outside `crates/` adds that path
  to its tier's inputs in `nx.json`.
- **A new test binary needs a tier.** `unit-tier` takes every binary the others do
  not name, so a new one lands in `onevcs:test` until it is placed; one that needs a
  credential or a pinned tool is excluded by name there and given an uncached target
  of its own, like `smoke` and `release_pr`.
- **Coverage is the union, never a tier's own.** Each instrumented tier's `test`
  runs `cargo llvm-cov --no-report` and keeps its profile at
  `target/coverage/<tier>.profdata`, its declared output, so a replayed tier restores
  it; `onevcs:coverage` depends on all of them and reports over their union at 95%
  (`scripts/coverage.sh`) — the same code and the same tests the one `--workspace`
  run measured before the split. So never add `--fail-under-lines` to one tier. The
  test targets set `parallelism: false`, because two tiers' raw profiles land in one
  directory and could not be told apart.

No test runs in two tiers: the filtersets in the `justfile` are the only allocation, and
`e2e-tier` names every tier split out of it, so a new split is excluded there too. Each
`test` target's inputs, in `nx.json` or its own `project.json`, name what its tests read,
so a change under `crates/` reaches every tier that reads it.
A list of sources is measured rather than guessed: what `llvm-cov export -summary-only` shows
covered in a tier's `target/coverage/<tier>.profdata` is what its journeys ran. One journey
that runs much more than its neighbours belongs to another tier.

## The tier that talks to GitHub

Every other journey here is offline, and the cost of that was measured rather than
hypothetical: `GitHub::change_checks` asked `gh pr view` for an `isRequired` field
that command has never returned, and `GitHub::check_log` asked `gh run view --job`
for a job by a check's *name* when it only ever accepted a job id. Both shipped
green for every release, because the only thing that had ever read them was a shell
script written beside them that answered to what they asked.

- **The scratch repository is configuration, never a constant.** `ONEVCS_SMOKE_REPO`
  names it as `owner/name` — an Actions secret of that name in CI, mapped into the
  step that runs `just smoke-real`, and the environment variable of the same name
  locally. Unset, every journey fails naming it; a repository whose name does not end
  in `-smoke` is refused before the first mutating call. Keep the identity out of the
  tree: a default would be the one place it leaks back in.
- **A whole run is about a minute and under a hundred API calls** — measured twice
  on a warm build, 58s and 65s wall clock, three pull requests opened and merged
  each time. The call count varies with how long the real Actions job takes to
  settle, because the checks journey polls a job it cannot hurry: 7 REST + 44
  GraphQL on the faster run, 29 REST + 54 GraphQL on the slower. Take the larger
  pair as the budget. That is the number to weigh when deciding whether to make
  `smoke` a required check, and the reason a journey should cover several methods
  rather than one. The checks journey then reads the same change request a second
  way, through the Actions API — a handful more REST calls, and the only way that
  path is proved from a machine whose credential would always take the other one.
- **A run is uniquely named** by journey label, process id, and its own scratch
  directory, so two runs at once cannot collide on a branch or a change request.
  Cleanup is a `Drop`, so a run that fails half way still removes its branch; what
  it can leave behind is a merged (or, on a failure between opening and merging,
  an open) pull request, which is deliberate — that is the evidence it ran.
- **The scratch repository declares no required check.** Its `change-direct`
  journeys still consult the host's checks — every change policy does, and opens its
  change request as a draft while they run — and a host that declares none has
  *answered*, so they proceed and the merge is the host's own to refuse. Under a
  credential refused classic branch protection that answer is incomplete, so a draft
  there waits `ONEVCS_DRAFT_CHECKS_GRACE_SECONDS` before it is read by the host's own
  marking. What cannot be proved there is the waiting: a publication
  that ends at a check going green stays covered by the offline tier, and this tier
  proves `change_checks`, `check_log`, and `merged_at` themselves against the real
  workflow the repository carries. Making its check required would need branch
  protection, which would then also gate every merge this tier depends on.
- **The honesty comparison has two legs.** `tests/e2e/honesty.rs` is the offline
  one and runs in every gate; `tests/smoke/honesty.rs` is the same comparison with
  real `Git` + real `GitHub`. Both reduce their streams with
  `tests/e2e/comparison.rs`, so neither can accept a difference the other rejects.
- **The credential is part of the backend, so ask `gh` only for what you read.**
  GitHub declines a field a token may not see by failing the whole `gh` call, so a
  query carrying one unreadable field takes down every caller of it — and only once
  there is something to refuse, which makes it look intermittent. Two rules follow:
  each call names the fields its caller reads (`tests/e2e/host.rs` holds it there),
  and a refusal stays a refusal — reading one as "no checks" is what lets a merge
  through. Granting the permission is the operator's move, not the parser's.
- **A fine-grained token can never read a check run, so the checks are read from
  GitHub Actions.** Not a scope to widen: GitHub offers no `Checks` permission for
  that credential class, so the REST check runs and commit statuses a publication reads
  are out of reach for `RELEASE_PLZ_TOKEN` and for anyone who authenticates
  `onevcs` the way GitHub recommends. `change_checks` and `check_log` fall back to
  the Actions API (`Actions: Read`), which reports one check per workflow job and
  addresses its log by job id, and the answer carries `sources` so a caller can tell
  Actions-only visibility from the whole picture. Three rules go with it: the
  fallback is taken **only** on a permission refusal, because answering from the
  narrower source whenever the complete one merely went wrong would drop whatever a
  third-party integration posted; which checks *block* comes from the repository's
  rulesets there, which do not report classic branch protection, so a
  classically-protected repository under such a token waits for a required check
  that never arrives rather than merging; and a credential that can read neither
  source is an error naming both refusals and the permission, never an empty list.
  `ONEVCS_CHECK_SOURCE` narrows the choice for an operator who already knows what
  their token can read, which is also how `tests/smoke/checks.rs` proves the Actions
  path from a machine whose `gh auth` would otherwise never take it.
- **Which endpoints that path may reach is an assertion, not a description.** The
  claim is that `Actions: Read` suffices, and that claim is exactly the claim that
  every call is one such a token may make — which no answer can show, because a
  developer's own credential reads the rollup happily and every stand-in answers
  whatever it is asked. `CHECK_ENDPOINTS` in `tests/e2e/host.rs` is the list, and
  the journey beside it drives a whole publication and asserts over the calls the
  substituted host recorded: the set of `gh api` paths reached is exactly that list,
  and no call reads the check runs on a commit, runs `pr checks`, or runs `run view`.
  Add an endpoint
  to the read and add it there.
- **A call whose output is content goes through `gh::invoke_content`, and a log
  that did not arrive is never an artifact.** `gh` will not print content carrying
  terminal escape sequences unless asked, and a CI job's log almost always carries
  colour, so both calls that fetch one pass `--allow-escape-sequences` and fall back
  once a `gh` predating the flag rejects it — that rejection comes while `gh` parses
  its arguments, so either generation costs one request. What arrives is stored
  unaltered; rendering an artifact safely belongs to whatever prints one. And a
  fetch that failed is an error, never an artifact holding the reason: an artifact
  reads as what the check printed. `publish` says so on stderr and records the check
  without its log rather than failing, because the log is evidence and `conclusion`
  is what decided the merge.
- **A log is asked of the execution's own job, never found by the check's name.** The
  job id is read off the details URL the reading itself carries, and the log comes from
  the per-job request (`repos/<repo>/actions/jobs/<id>/logs`) on either check source. A
  name is not one execution: a re-run or a second trigger puts a second run of every
  check on one commit, and a name search picked either — and `gh run view --log`, which
  it used, is refused while any job of the run is going (onevcs#632). A check's name
  never enters the argument vector, so `addressable` is not what it is checked by: it
  refused whitespace, and every matrix job is named `check (macos-latest)`. This build
  refusing a name and the host declining to produce a log are two answers and read as
  two, because the next move differs.

## Releases are what follows a landing, and two distinctions carry the whole thing

`releases.rs` is the document, `probe.rs` runs a probe, and `release.rs` is
everything else. Six things are easy to undo by accident.

- **The registry is not part of this feature.** The releases document is at
  `$ONEVCS_HOME/releases.yml` and nowhere else, no release verb reads or writes the
  registry, and its version did not move. Adding a key there is the reflex to
  resist: builds already in the field declare `deny_unknown_fields`, so the first
  host to configure a target would stop every one of them.

- **Every state-root document is read leniently, and written back whole.** The
  registry, the rules file, the releases document, and the release record each
  accept a version above the newest this build knows and keys it has no opinion on;
  `remainder.rs` hands those keys back when a verb rewrites the document, and a
  write never lowers a declared version. Still refused: a version below the oldest
  readable one, a required field (named), and a key refused *by name* — the rules
  file's `gate:` at version 3. `tests/e2e/state_root.rs` is the other half: it scans
  for a spawn reaching the binary without a scratch state root, because leniency
  makes a stray invocation harmless and only the guard stops there being one.

- **The style is the shape, not a label.** A probe lives on `ReleaseMethod::Automated`
  and nowhere else, so `ReleaseTarget::probe()` answers `None` for a human-step target
  by construction. `release::ask` takes the `&Probe` its caller already found rather
  than reading one off the target, so there is no spelling of that call that could
  start a subprocess for a target with nothing to run — and the absence of a
  `release-probed` event is what a journey checks that by.
- **"Not answered" is not "not released".** A timeout, a non-zero exit, a spawn
  failure, and output that is not one usable line all answer the first. A consumer
  holds indefinitely on it and acts on the second, so nothing may collapse them —
  not the library answer, not the rendering, not the event payload.
- **An unestablished baseline is not a baseline, and waiting cannot make it one.**
  A probe that did not answer at a landing left this crate not knowing what was out
  *then*; a probe answering a version later cannot repair that, because the release
  carrying this very change may already be in it. Exactly one later answer does:
  `NoRelease`. A landing this crate never probed at all — a target declared after it
  — is the same state and is answered the same way.
- **A probe's output is untrusted data.** It is parsed, quoted into a message with
  `{:?}`, and carried as a JSON string; it reaches no shell and no template. The one
  place a probe *command* is a command is the `sh -c` line an operator configured.

Baselines are captured by the publication, on its own stream, and best effort like
the landing record beside them: the change has already merged, and failing it over
a footnote would send somebody to land work that is landed.

## Two release documents, and neither is the other

`releases.rs` and `release.rs` are the **host's** half: `$ONEVCS_HOME/releases.yml`,
which says what this host waits on, per repository. `declaration.rs` is the
**producer's** half: the `release-targets.toml` a repository carries at its own root,
which says what that repository publishes. The canonical schema for the second is
`docs/contract.md`'s amendment, and six repositories write against that text and
nothing else — so it is the one place the schema is stated, and a field added to the
type without being added there is a field five other repositories will never write.

Three things are easy to undo.

- **They are two formats on purpose.** A repository declares what it publishes and a
  host declares what it waits on; a host waits on a target nobody has published yet,
  and a repository publishes things no host waits on, so reconciling the two into one
  format makes one of those facts unstateable. `the_two_release_documents_stay_two_formats_and_the_contract_says_why`
  in `tests/contract.rs` is what keeps the argument in the file.
- **Deciding between them is *only* in `release::resolve`.** Nothing in
  `declaration.rs` reads the host document, and `release.rs` reads a producer's in one
  function and nowhere else — see the three layers below. A second call site that
  consulted both would answer the precedence question by accident.
- **A short name is `TargetName` and not a second name type.** It is what the host
  document calls a target, what a `--target` operand takes, what a release record is
  keyed by, and what a consumer's plan names — one vocabulary, validated in one
  conversion. The registry-qualified `id` beside it is a different thing and cannot
  stand in for it: one repository publishes both `pypi:onejudge-cli` and `pypi:onejudge`.

Reading spans `OLDEST_SCHEMA_VERSION..=SCHEMA_VERSION` and stays lenient above it: a
later schema's keys are ignored, and an unrecognized key at a version this build knows
the keys of is refused **by name**, naming the version the *document* declared, because
the likeliest defect in a hand-written file is a typo and reading `manifset` as an
absent `manifest` publishes an answer nobody declared. **The two constants are two
promises and neither implies the other** — a producer writes `SCHEMA_VERSION`, a
consumer reads from `OLDEST_SCHEMA_VERSION` up — and version 2 is the npm scoped
identifier form rather than a key. A version 1 declaration naming a scoped package is
read rather than refused: six committed declarations already do, and the version says
what a producer *states* about their file, not a second gate the identifiers pass
through. Version 3 is the first bump that adds a **key** —
`target.adoption_instructions` — so unlike version 2 it cannot be left unstated: a
document at 1 or 2 naming it is refused by name, and the refusal says which version
declares it. `tests/golden/release-declaration-v*.toml` are the committed documents
that hold all three versions readable, and they declare the same two artifacts on
purpose, so the journey comparing them states exactly what each bump moved. And a rendering answers the
declaration alone — a producer's comments were never read, so writing one back over
their file deletes the reasoning that is the most valuable thing in it.

## Adoption instructions are producer knowledge, and this crate does not render them

`target.adoption_instructions` is the minijinja template a consumer of that target is
instructed by, declared by the repository that publishes it because a dependent would
otherwise guess — and guessing has been wrong here. Four things are easy to undo.

- **This crate carries the template and never renders it.** The variables a template
  renders against are the consumer's — a plan node id, a branch, a landing commit — and
  a renderer here would be a second answer to what a producer wrote, differing from the
  consumer's. So there is no render on the library surface and no verb: `onevcs release
  declaration` prints the template as the producer *wrote* it. `InstructionTemplate`
  derefs to `str`, which is how a consumer gets at it, exactly as `Prose` does.
- **The template parses in its `TryFrom<String>`**, alongside non-empty and the 4000
  **byte** cap, so a producer's syntax error is refused in the document they wrote
  rather than at a consumer's render on a machine they will never see. What a template
  *renders against* is deliberately not checked: a build refusing an unknown name would
  refuse variables the consumer has and this crate does not.
- **`ReleaseTarget` carries the field too**, copied across by `from_declaration`, so
  `release_targets`' `targets[..].adoption_instructions` is the template that survived
  the three layers. Layer 3 still replaces a target **whole** — *a half-host,
  half-producer target is a probe nobody wrote*. Composition happens inside minijinja
  instead: the producer's template is registered under the name `producer`, and a host
  template may `{% extends "producer" %}` and override `{% block adopt %}`,
  `{% block verify %}` or `{% block caveat %}`. One naming no `extends` replaces
  wholly. `a_host_template_composes_with_the_producers_through_the_three_layer_resolution`
  in `tests/e2e/discovery.rs` drives that through the real resolution and holds the
  probe half whole at the same time.
- **A declaration is held to the version it declares, on the way *out* as well.** A
  document at 1 or 2 naming the key is refused by name before it deserializes; a
  `Declaration` a caller **built** has no such gate, so `validate` refuses one whose
  `schema_version` predates the key — otherwise `render_release_declaration` would
  write a file its own reader refuses.

## A repository's targets come from three layers, and `resolve` is the only place

`release::for_repository` is where the producer's declaration and the host document
meet, and `release::resolve` is the whole of the precedence: the producer's targets in
its own publication order, a host target the producer does not name appended, and a
host target it does name replacing it *in the producer's position*. The order is stated
in `docs/contract.md` and held there by
`the_precedence_among_the_three_layers_is_stated_rather_than_left_to_read_order`;
`tests/e2e/discovery.rs` drives every ordering through the binary and the library.
Five things are easy to undo.

- **Where a declaration is read from is the same question as where a script probe
  runs**, so it is the same answer: `probe::Checkout`, the registered publication
  checkout on its base. A declaration read off the branch a dispatch is authoring is a
  declaration that dispatch can rewrite. Asking a second way would let the two drift.
- **Every reason there is no such checkout is `Unreadable`, never `Undeclared`.** A
  repository whose declaration this build could not read must not answer as a
  repository with no targets: a consumer that read "no targets" from a document that
  failed to parse stops waiting for a release that is coming. That is the same
  distinction `NotAnswered` keeps against `NoRelease`, at the layer where targets are
  discovered rather than probed, and it is why `DeclarationSource` has three variants
  rather than being an `Option`. Every refusal about a target that is not there says
  so — `RepositoryReleases::unknown` is that clause, and it is empty in both states
  where the answer is complete.
- **An override replaces a target whole and never merges its fields.** A target is
  `{name, style, body}`, and a half-host half-producer one is a probe nobody wrote.
- **A declared target's probe is the declaration's own `probe` given that target's
  `id`** — one script, one registry-qualified identifier, one answer, which is the
  contract the canonical schema fixes. A declaration naming no probe leaves nothing to
  run, so its targets are human steps whose action names `release acknowledge`; the
  absence of a `release-probed` event is what a journey proves that by.
- **`default_target` stopped being decidable from the document alone**, because a host
  naming the producer's `crate` and declaring nothing itself is correct. So
  `honours_default` is asked twice through one function: at load for a rule that says
  `declaration: ignore` — where the rule *is* the whole answer — and of every
  resolved repository. Restoring the load-time check for every rule would refuse
  correct documents.

## A finished branch is retired only on a proof, and the default is keep

`retire.rs` is `onevcs retire`, `reclaim`, `retire-finished` and `supersede`, and the
automatic moments that run the same pass — `session close` (after `workspace::close`,
in `Git::close_session`), `onevcs sweep`'s `finished-branches` family, and
`retire_finished`. The shapes are the retirement amendment's in `docs/contract.md`,
which two other repositories restate, so a field or a word here is not this crate's to
rename. Seven things are easy to undo.

- **Every automatic path acts host-wide, so every automatic retirement is lossless.**
  Only `reclaim`, asked by a person, deletes a branch that still differs from its base.
  A read that fails anywhere is `keep` / `unknown`, never a proof that did not need it.
- **A census lists the pool directory and `runs/` itself**, not only what a session
  record names: a slot clone whose record was forgotten still holds branches, and
  `workspace::checkouts_of` does not see it.
- **What is deleted is exactly what was classified.** The tips are read again right
  before deleting, every local deletion is `update-ref -d <ref> <old>`, the origin's is
  `push --delete --no-verify` under `--force-with-lease`, and a copy that moved puts
  every deleted copy back before the branch is classified again. `--no-verify` because a
  deletion lands nothing and must not run a merge-path gate.
- **A slot is returned, never removed** — under the placement lock and its own
  occupancy lease, after fetching its clone so it lands on the base's current tip.
- **`Reach` is how far a census may go, and a dry run never moves a ref.** `Offline`
  is `recoverable` (records and local refs; it never asks a host and stays inside the
  cost journeys' process budgets and the `--session`/`--label` narrowing); `Remote`
  asks the origin and fetches objects with `--refmap=`; `Fetch` is a retirement that is
  going to act. Either of the last two asks the origin **once per identity** —
  `git::remote_branch_tips`, one `ls-remote --heads` — and reads every branch's and the
  base's tip out of it; `Census::copies_now`, the read immediately before a deletion, is
  the only per-ref read of the origin left, and it and the local re-read go past the
  pass's memo (`git::unremembered`).
- **A pass reuses a verdict only for the derivation, and only under an equal key**
  (`verdict.rs`, the verdict amendment in `docs/contract.md`). `Census::classify` asks
  the fresh checks first and last — base, live holder, exclusion, unreadable copies, then
  `worked_in` (checked out, dirty) — and `Census::verdict` in between is the only thing
  a record answers. A key that leaves out something the derivation reads is a false
  reuse, and a false reuse can be a false retirement: when the derivation starts reading
  something new, it goes into `Census::key` in the same change. A host answer that could
  not be heard, a stream with a gap (`status::recorded_digest`), and a listing that
  failed are never unchanged, and an `unknown` verdict is never recorded.
  `tests/e2e/verdicts.rs` holds each input to forcing a fresh derivation, and each
  fresh check to winning over a record that says `retirable`.
- **A branch is merged only on its own repository's change request**, merged at a head
  the host reports (`RemoteHost::merged_head`, `headRefOid` in the same `gh pr view`)
  that carries the branch's content (`git::carries_content_of`). Records are scoped per
  event (`status::Scope`): an event counts for an identity by its `identity` label, or,
  unlabelled, only where every change-request URL it names is in that repository — a
  legacy branch-keyed stream is one per branch *name* and holds every repository's
  publications of it. An unlabelled event naming no change request proves nothing for
  anybody. A landing record without the reported head never stands in for asking, and
  the base's history never answers for the host. `tests/e2e/own_change.rs` is the
  incident replayed over a committed legacy stream.
- **A retired branch still answers `status`, `landing_status` and `release status`.**
  It resolves through its `branch-retired` record, reads as landed where it was retired
  `retirable`, and names the commit on the base its work reached — which is what a
  release is compared against — found by `status::landed_on_base`. Its change request's
  URL and its recorded landing (squash) commit resolve to it too, even where the stream
  that opened it — a branch-keyed verb's — names no identity: the `retirable` record
  written after the opening is what attributes it (`status::retired_landing`), and a
  recorded landing commit is asked before the branches that merely carry it since
  (`status::by_landing`). A change request that never landed and whose branch nothing
  holds stays unresolvable.

**A sweep spends a host call only on what could have changed**, and three records hold
that. A merge this host recorded from the host's own report is settled and never asked
about again, whatever its copies hold since. An answer about a change request that can
still change — open, or closed without merging — is kept under `$ONEVCS_HOME/host-answers/`
(`verdict::Answers`) and taken by every pass on the host for two hours, under a key of
everything *local* that could move it: add what the consultation newly reads to
`Census::answer_key` in the same change, as with a verdict's. A read the host failed is
never kept, so it is the one question every sweep repeats. And each session record and
stream is read once per process (`remembered.rs`, keyed on the file's identity and
times), which is what makes a caller's per-identity loop one read of the host's records
rather than one per identity; that listing happens before `checkout_reads::teardown` is
taken and nothing may move inside it. `tests/e2e/settled_reads.rs` holds all of it, and
`ONEVCS_RETIREMENT_DIAGNOSTICS=<file>` is how its journeys see the order.

## An operation says what it asked of its host

`remote_calls.rs` counts every call a `RemoteHost` implementation starts, on the thread
that starts it, and the `remote-calls` event reports them; the amendment in
`docs/contract.md` is the surface and `onepipeline` sums it. Four things are easy to undo.

- **The count is at the one place a call starts.** Every `gh` process goes through
  `gh::output_with_env`, which counts after `spawn` succeeds and before the answer is
  read: a refused call is a call, one that never started is not. A second spawn site is
  a call nobody reports.
- **The label is the implementation's.** `gh::kind_of` is GitHub's whole vocabulary;
  nothing outside `gh.rs` names `rest` or `graphql`, and a second host brings its own.
- **The outermost record on a thread reports, and reports everything unreported.** Most
  verbs open their stream after the reads they record, read the host again after it has
  closed, and open others inside themselves, so `Stream`'s drop asks `remote_calls::leave`
  and only the last one out writes the event. `run_with` and `host::within_one_operation`
  are records with no stream of their own (`remote_calls::scoped`): what they leave goes
  to the last stream that closed inside them, which is how `change describe`'s read-back
  is counted. A `sibling` is not a record. A new long-lived `Stream` held across
  unrelated work would swallow that work's calls into its own event.
- **A pass over finished branches takes exactly its own.** `RemoteCallsReported` marks
  the tally per identity and takes what was made since, onto the `finished-branches`
  stream with `identity` and `pid`; it is declared before the census so it reports after
  the identity's turn is given back, and what it took is not reported again by a close
  it ran inside. `tests/e2e/remote_calls.rs` holds every count to the `gh` double's
  ledger.

## The disk is a resource, and one retention rule frees it

Every branch-keyed landing cuts a run root, and `sweep.rs` holds the only rule that
removes one — its build output when the landing ends, and the rest once its evidence
is past the floor. It is asked two ways and they are the same judgement: deliberately, as
`onevcs sweep` over every family, and by `sweep::enforce` from `branch::prepare`, as
a landing cuts the next run root under its own family. The second is what makes it a
*rule* rather than a chore — nothing else runs between two landings on a host that
publishes all day. A pass that could not run is a warning on stderr and never a
refused landing: what it reclaims is the *previous* runs' leftovers, and losing a
publication to those is the failure the rule exists to prevent.

Seven rules govern how it decides.

- **Proof, never inference.** A workspace is removed only where this crate can show
  it is finished. Every other answer retains and reports why.
- **A question that could not be finished is not an answer.** Whether emptying a
  workspace is this host's to do is asked by writing into every directory the removal
  would have to empty; a probe that could not be undone proves nothing and retains,
  and none of them may be left looking freshly written — the age floor reads that
  clock on the next run.
- **A landing holds its own run root's lease**, and it is the lease `recoverable`
  reads, through the same function, so the two cannot come to disagree about who is
  inside a workspace. Nothing a lease is held on is removed, and nothing inside it is
  signalled.
- **The evidence outlives the failure by the age floor**, which is
  `sweep::DEFAULT_MIN_AGE_HOURS` where nobody says otherwise. The merge path's
  preserved logs live under the run root — which outlives the worktree the
  publication was built in — so reclamation is the only thing that takes them.
  Work no origin has keeps its workspace past the floor as well, bounded by
  `workspace::RETAINED_DEAD_RUNS` itself: one bound on one question, asked of the
  lifecycle clones there and of the landings' workspaces here.
- **What "no origin has" means is `vcs::collect`'s question and not a second one**,
  so the report that offers work for recovery and the rule that keeps its workspace
  cannot come to disagree. Publication squashes, which is why ancestry alone cannot
  answer it — and whether the work reached the base is `landed::decide`'s four tiers
  rather than a comparison of trees, which is that module's last tier and the one it
  says must never answer `yes`. A branch decided landed is reclaimable, one landed
  **in part** is retained for the commits above the landing, and `no` and undecidable
  retain.
  `the_two_reports_answer_one_piece_of_work_one_way` in `tests/e2e/sweep.rs` is what
  detects the divergence the doc comment forbids, and it is asked of both real
  reports through the real binary.
- **A landing releases its own build output as it ends** (`sweep::release`, run by
  the drop of the `Tenancy` that is the `Landing`'s last field — so on every ending,
  a refusal in `prepare` included, and before the branch's publication lease goes).
  It asks the proofs above but the verdict and the floor, which stand in for an end
  the landing knows first-hand, and adds one: a branch `unpublished_work` names keeps
  the workspace unless the checkout the branch was read out of reaches its tip. It
  removes everything but `KEPT_ON_RELEASE` — the preserved logs, which `push` events
  name by path, and the `released` mark that lets `judge` own a run root with no clone
  and reap it past the floor. A record that must outlive the build output goes in that
  list. The sweep's journeys cut their leftovers the two ways a whole run root still
  outlives a landing (`left_behind`, `killed_at_its_gate` in `tests/e2e/sweep.rs`).
- **Reclaiming a workspace stops what it left running** (`processes.rs`), because
  unlinking files a live process holds open frees none of their blocks — a
  publication runs the repository's own verification, and verifications start daemons
  that outlive it.
  Nothing live is signalled, and neither is this process or anything it descends
  from: an operator who ran a sweep from inside a workspace is not a daemon. A
  workspace whose holders would not stop is kept and reported rather than
  half-emptied.

The flag surface is shared with `oneagentgraph sweep`, spelling for spelling and
default for default; neither side may amend it alone. That includes `--format
text|json`, which is why the report's JSON form is not this crate's usual `--json`.

**The report is one value rendered two ways, and every family it names is examined
or owned.** `--format json` is `sweep::Report`'s `Serialize` and the text form is its
`Display`, so neither can say something the other does not; the field names are an
approved amendment in `docs/contract.md`, and
`the_json_report_is_the_text_report_and_every_family_it_names_is_swept_or_owned`
holds both forms to the fixture spelled there. A `NotExamined` entry's `owner` is
never empty — it names the verb or the operator action that reaches the family,
because the consumer host used to compose that list itself from the prose — so a
family this verb newly leaves alone is added with its owner, in the code and in the
amendment's fixture, or that journey refuses it.

**A session's own run roots are reaped by `workspace::reclaim`, and the occupancy
lease is not what proves one abandoned.** The lease is per command and outlives
none of them — `open` takes it shared and drops it as it returns — so a dispatch
working in its worktree for hours holds no lease at all, and reading an exclusive
take as *nothing is working in here* deleted three live dispatches inside ninety
seconds of their launch. So `reclaim` asks the session records first, exactly the
way `vcs::held_by` asks them of a branch: an open record whose owner is that same
process, still running, is never a candidate, whatever its clone has committed and
whoever holds the lease. The lease is asked afterwards and still answers for the
command that is inside a run root *now*, which is the state a record does not
cover; a run root no record names has only that answer, and is reclaimable, since
protecting it would make a refused open's litter permanent.

**What another session reads must stay openable while siblings work.** Windows
Git config readers do not share deletion; ref readers do. Never replace unchanged
shared configuration or refs. Upgrading retention settings must preserve config
parseability throughout the write, including buffered readers and a final backslash
without a newline. A session's first repository check needs the same lender
protection as its later reads. Only registered checkouts lend objects: an idle slot
can have a worker whose occupancy no lender lease covers. Keep searched clones
protected against reclamation, and run sibling Git reads outside session trees so
close does not mistake them for workers. An open reclaims before its own continuation
search, never while holding it: `flock` refuses its own process's search leases to its
reclamation too, which then reclaimed nothing and left every later search reading
every clone (`tests/e2e/git_starts.rs` counts that cost). Yield identity turns while waiting for
placement: its holder may need a checkout read before releasing placement.

**A close is held to the same standard, and refuses rather than skipping.**
`workspace::close` asks `processes::holding` of the run root — the one answer this
crate has for *who is in here*, a live process's own working directory — and
refuses on any holder, naming each and leaving the caller to let the dispatch
finish or stop it. The shared lease it takes proves nothing: every other shared
holder succeeds beside it. A silent skip would be worse than the removal, because
the record would then say `closed` and reclamation protects only an *open* one — so
the live dispatch would be working in a directory nothing holds for it, which is the
same destruction reached one verb along. Whatever the worktree still holds
uncommitted is committed behind the incomplete-step marker first, since `git
worktree remove` forces past an unclean tree.

**Naming a holder is naming its parent, its state and how long it has been running**,
which is `processes::Holder`'s own rendering and the reason `Vitals` exists. A refusal
carrying only a pid and a directory named a copy process orphaned to init and spinning
for twelve minutes in the words it names a live dispatch in, and the operator's move is
opposite in the two cases. Two rules hold it: a detail this host would not answer reads
as *unanswered* rather than as a value, and none of the three selects, spares or
signals anything — occupancy is still the working directory and nothing else. The
refusal stays a refusal, with no flag past it and no path that stops a holder: which of
"let it finish" and "stop it" is wanted is not this crate's to decide.

**A record is forgotten when nobody is left to answer for it, which takes two
answers.** `workspace::holders` drops one whose recorded owner is no longer that same
running process **and** whose run root no live process is working inside, so the list a
caller reads carries only records somebody can still be asked about and a refusal that
matters is not buried under litter. `Record::owner_is_running` is the first, shared with `liveness`, so a
closed session an embedding process opened is still reported while that process runs
and a recycled pid is not an owner. `processes::holding` is the second, and it is the
one that makes the first safe to act on: `onevcs session open` prints a token and
exits, so a session opened from the command line has no owner process from that
instant while its dispatch works in the worktree for hours — dropping the record then
would take the run root's protection in `reclaim` with it, which keeps one only while
an *open* record names it, and hand a live directory to the next `session open` to
reap. Same answer, same reason, as the close refusal above. Ask the owner first: it is
two file reads, and the occupancy question walks every process on the host.

## A slot is a run root that survives its session, and one proof says whether it is idle

`pool.rs` is the pool — the slots under `<identity dir>/pool/<n>/`, each a `clone`, a
`worktree` and a `slot.json` — and `workspaces.rs` is the host file that sizes it,
`$ONEVCS_HOME/workspaces.yml`, read leniently like the other two host files and
matched on the one `RuleMatch`. `workspace::open` asks `pool::place` where a session
goes and cuts or takes the slot itself; `workspace::close` returns one through
`return_tree`. Eight things are easy to undo.

- **A slot is structurally a run root.** Its directory is the session record's
  `run_root`, so the occupancy lease, `processes::holding`, the dirty-tree
  preservation, the hand-back and the stray-work refusal all address it unchanged;
  `Record::slot` is the one thing that says a close returns it rather than removing
  it. `reclaim` walks `runs/` alone, and `sweep` names the pool as outside its verb.
- **Idle is decided from the records and nothing else.** No open record names the
  slot, and its maintenance claim is void — null, or naming a process that is gone,
  which the next reader clears. An open record whose owner exited still holds its
  slot, for the reason `reclaim` keeps such a run root: a session opened from the
  command line has no owner process from the instant its token is printed. Do not
  add a liveness test here; `sweep` forgetting the record is how such a slot frees.
- **Placement is serialized per pool and each slot is taken under its exclusive
  lease.** `pool::place` holds `pool:<dir>` from the survey to the record's save, and
  takes the slot's own occupancy identity exclusively for the same span — which is
  why a slot takes no shared lease in `open`: an exclusive take and a shared one on
  one file cannot be held together. `prune` and the shed skip a slot whose exclusive
  take fails, exactly as `reclaim` skips a run root's.
- **Shedding measures against the file's pool, never `--pool` or `ONEVCS_POOL`.**
  Both are per-process and govern only where that session is placed; a per-process
  value that removed slots would take the warm pool down every time a dispatch was
  handed one. `Resolved::file_pool` is the number, and `Resolved::pool` the request's.
- **A slot is bound to its lender.** `slot.json` names the execution checkout, and a
  request lending from another never takes it — a retained branch may reference
  objects only the old lender holds. A broken slot (clone or worktree missing or not
  a repository, record unreadable) is recreated in place by the session that would
  take it — rebuilding only what is broken: a clone that is still a repository is
  kept with every ref it retains and its record or worktree rebuilt beside it, and
  only an unusable clone is cut again from the lender.
- **A closed record on a slot owns its tree only until the slot is returned or
  taken.** `Record::tree_is_its_own` is the one place that decides it, and `spent`,
  `holds_unpublished_work`, `adopt` and `close` all ask it first: a publication closes
  the record and leaves the return to `session close`, and between the two the tree
  is still the session's — `settle_slot` returns it on that session's behalf when the
  next open takes the slot — but once a later session is in the slot, reading its
  uncommitted work as the closed session's, counting its worker as the closed
  session's occupant, or committing its tree onto the closed session's branch is the
  defect every one of those checks exists to prevent.
- **A return deletes the session's branch ref only where the hand-back copied it.** A
  branch the checkout would not take stays in the slot's clone, is reported
  `retained`, and is the one reason `pool prune` and the shed keep an idle slot:
  `retained_branches` asks whether the lender reaches the tip, the same test
  `stranded` asks of stray work. A later session's `stray_work` passes over a branch
  another closed record of the identity names, because that record answers for it.
- **`worktree_of` reuses a directory through the record's existing `run_root` and
  `slot`, and adds nothing to the stored record**, so an older `onevcs` sharing the
  state root reads every record it writes. Two closed records may then name one run
  root, which is why `tree_is_its_own` asks `OpenRoots` of a closed run-root record too.
  A run root is claimed *before* the continuation's search, which leases every closed
  run clone it reads and would keep the exclusive claim out (and `checkouts_held` skips
  a closed record whose clone is gone, which a claimed leftover is). A held slot is a
  wait, never a decline: the same `PoolExhausted` and `admitted: false` as a full pool.

`pool/maintain.rs` is the one verb that writes the maintenance claim, and four things
about it are easy to undo. **It holds no schedule**: `--older-than` is the caller's
interval, measured against `last_maintained` on the slot, and the attempt is what is
stamped — success, failure or timeout alike — so a broken script costs one run per
interval rather than one per idle tick. **One slot per identity at a time**: the
identity is maintained under `maintain:<pool>` held for as long as every command takes,
and each slot is claimed under the placement lock with its state re-read *then* — never
holding the placement lock across a command, which is what keeps `open` from waiting.
**The command is bounded the way a git command is**: its own process group, both pipes
read as they arrive, the group ended when the bound fires; a second spelling of that
would be a second answer to what a fired bound takes down. **Busy is not broken**: a
slot a live claim, an occupancy or a process inside it keeps this run out of is
`Unavailable` naming that holder, and `Broken` is reserved for a clone, worktree or
record that waiting does not mend — a consumer routes on the variant, and one that had
to parse the reason to tell an unusable slot from a busy one reported false breakage
every time a pass met a session's leftover worker.


## The public boundary is one check, and nothing is exempt from it

`boundary.rs` holds the shapes the contract's public-boundary amendment fixes;
`boundary/` holds the check. Eleven things are easy to undo.

- **One matcher, and it is `privateterms`'.** Normalization, word boundaries, what each
  `TermMode` accepts, the phrase exemption, replacement and locator screening are the
  private-terms specification's, implemented by the `privateterms` crate; the declaration
  model and its TOML/YAML parsing are that crate's too. `boundary check`, `sanitize`,
  every publication, export and the exposure audit (`crates/onevcs-exposure-audit`) all
  match through a `privateterms::Matcher` (`TermMatcher` wraps one); a second comparison
  anywhere is the drift this exists to prevent. `boundary/keys.rs` compares *names*
  during derivation and searches no text. What is onevcs's is deriving terms and finding
  the levels (`boundary/scope.rs`): the repository level from the committed tree, the
  directory levels above **registered** checkouts only (never a session worktree), each
  read once per call, and the `$ONEVCS_HOME` fallback.
- **Replace is for prose, reject is for everything a commit carries.** `boundary
  sanitize`, a change request's body and a review reply are rewritten; a title (the
  landed subject), commit messages, added lines, paths, branch names and every
  `local-direct` field stay reject-only, and every check still rejects a replaceable
  hit. `boundary terms` is the one answer that names terms: stdout only, never stderr,
  evidence or a log.
- **Every public write asks before its first remote mutation, and no caller is
  exempt.** `publish::hold_to_the_boundary` runs after the subject is known and before
  either publication path pushes; `preserve`, the merge train's push and `describe_change`
  call `boundary::evidence` directly. A new verb that writes to a remote adds the same
  call, and a flag or label that skips it is a defect, not a feature.
- **Refusals are neutral, and the detail is private.** A refusal names the surface and
  never the term, identity or path; the detail goes to `$ONEVCS_HOME/boundary/evidence/`
  (0700/0600). That includes what is printed *beside* a refusal: a publication's
  hand-back line drops the branch name when the failure is the boundary's
  (`evidence::is_boundary_reason`), because the name may be what was refused.
- **Unknown is private, and a refused probe is unknown — but never an unchecked write.**
  `visibility::refresh` records the host's answer, a rule's override, or — on a refusal
  (`404`, `401`, a `403` that is not a rate limit) — `unknown`; never the last answer.
  Every identity that is not public contributes terms. A write skips the screen only
  where `visibility::screening` says its destination is *verified* not public; a hosted
  destination the host refused to say about is screened.
- **A probe the host did not answer is neither an answer nor a refusal.** Rate limited,
  `5xx`, or no HTTP response at all (`gh::Unanswered`, read off `gh api --include`'s
  status and headers) is asked once more of GitHub's GraphQL API, whose allowance is
  separate (`GitHub::visibility_by_graphql`), and its answer is recorded as a REST one
  is. A REST refusal is an answer and never reaches GraphQL. Unanswered by both, it
  records nothing — the last recorded answer stays in the registry, but is never
  *answered* from, since a repository made private since would read as public; `inspect`
  says `unknown` — and the write is held
  as `Unavailability::HostVisibility`, exit 2, before a term is derived. Screening it
  instead read every repository whose answer was lost as private, and refused public
  work for carrying its own destination's name (onevcs#432). The reason is built from
  the status and headers alone, because what `gh` writes can name the repository — and
  being unavailable, the check redacts every locator, so its evidence keeps the
  destination as `<redacted identity 1>` and what `gh` wrote as `<redacted detail>`.
  The evidence file's own path, printed in every refusal, is a locator too: screened by
  the call's matcher on a refusal and redacted on an unavailable check
  (`evidence::printed_path`).
- **A kept answer serves reads, never this crate's own writes.** `inspect_repository` and
  `inspect_repositories` go through `visibility::known`, where `may_use` alone decides what
  a kept answer is good for; `screening` and `refresh` must never call it. A wrapper around
  a `Hosting` forwards `ask_together`, or its callers lose the one question.
- **GitHub hides classic protection without an error.** A credential that does not
  administer a repository reads `branchProtectionRule: null`, so `boundary/github.rs` asks
  `viewerCanAdminister` beside it; dropping that reads "not shown" as "nothing required".
- **A removal never refuses.** Every parent diff is held to the addition rule; text
  added and later removed is refused for its addition, including across a merge.
- **Terms come from committed trees.** `boundary/manifests.rs` reads the commit `HEAD`
  names through git's object store; reading a worktree file there is reading what a
  dirty tree happens to say. Anything it cannot read is `Unavailable`, which a write
  treats as a refusal.
- **The host's public phrases narrow the check, so they are read strictly and only
  where they could matter.** `$ONEVCS_HOME/public-phrases.yml` is the one host file
  read with no leniency (`boundary/phrases.rs`): anything this build cannot read exactly
  is `Unavailability::PublicPhrases`, never a shorter list, and only a missing file is
  none. `scope::Derived::matcher` reads it only when there is a rule, so an empty scope
  still reads nothing; and the exemption is judged inside the crate's matcher on the
  very text each hit was found in. A refusal and its evidence name the file, never a phrase.
- **Registry version 7 is stamped by a write, never a read.** A version 6 document is
  read as this shape and left byte for byte as it is (`store::SHAPE_SINCE`) until
  something writes, so a read never rewrites shared host state for a version that moved
  no key it carries.

`onevcs export` writes objects and one local ref into the destination's registered
checkout with git2 and pushes nothing; the ref is cut last, so a refusal leaves no
branch. `rules apply` is strict where `policy::load` is lenient — it refuses a key the
types do not read back — because a misspelt key an operator believes is installed is
worse than a refusal.

## `onevcs host` asks GitHub and nothing else

`host_query.rs` is `onevcs host`, the read-only queries a CI/CD time budget makes; the
amendment in `docs/contract.md` is the surface, and other repositories' budget nodes name
its command lines. Four things are easy to undo.

- **No state root, no registry, no `Hosting`.** The repository is the caller's
  `OWNER/NAME` and the host is `gh` through `gh::attempt_with_env`. A query that resolved an
  identity would migrate a CI job's registry on contact; `the_queries_leave_the_state_root_exactly_as_they_found_it`
  holds every file byte for byte.
- **`Reader` owns every request and records it first**, including binary artifact downloads, so `cost.requests` is
  every request made — a failure's too: a query body runs inside `Reader::answer`, which
  attaches the reader's cost to any `HostQueryError` it returns, so no call site attaches it. The journeys hold it equal to what the replay served *and* to fixed
  totals (27 for v0.72.0, 6 + 2 per pull request for the new shape): a new read moves both.
- **Every selection rule has a journey that fails without it.** A rule that changes moves
  its journey, the amendment's text and its field block in the same change; the field
  block is held to the generated schema in `tests/contract.rs`.
- **The fixtures are real responses, scrubbed.** `tests/fixtures/host-queries/` holds
  GitHub's own recordings, served by sidecar; an entry that serves one for another request,
  or leaves runs out of it, says why. Record a missing response read-only with `gh api
  --include --method GET` from a public repository and run `onevcs boundary check
  --destination public` over it before committing: a response's commit messages and author addresses can name a private
  organisation, and no answer field is what carries it.
- **Sent and charged are held apart against a stand-in that sees real `gh`.** `artifacts`,
  `commits` and `merged-change` are journeyed in `tests/e2e/host_queries/stand_in.rs`, which
  runs the `gh` on `PATH` with `GH_HOST=github.localhost` and `HTTP_PROXY` at a loopback
  listener, so a conditional request's `If-None-Match` and the 304 arrive as GitHub would
  see them. That is why a followed `Link` is handed to `gh` as its path and query: a full
  `https://api.github.com/` URL would leave the stand-in for the real host. A journey that
  finds no `gh` on `PATH` fails rather than skips.

## `onevcs usage report` is another crate's answer

`src/usage.rs` implements `onevcs_usage_report::Host` and decides nothing: its requests go
through the one `gh` spawn site and its locks are this crate's. How a report is decided is
`crates/onevcs-usage-report/AGENTS.md`'s.

## Recording a `gh` changes nothing its caller sees

`src/usage/` records each request of every `gh` this crate starts (`gh::start`) or stands in
front of (`onevcs gh`, behind the shim); the amendment in `docs/contract.md` is the surface.
Six things are easy to undo.

- **`gh`'s debug output is its private format.** `tests/fixtures/gh-debug/` is what real `gh`
  printed, with its README saying how each was captured; a new shape is captured, not imagined.
  `gh` writes no `HTTP/1.1` on a request that followed a redirect, and no rate-limit header on
  a 404.
- **Nothing in a burst says whose a line is.** Each goes to the first request still lacking one
  like it, and `X-Gh-Cache-Ttl` is taken as said of all of them: the answer's `Date` is what
  tells a cached one apart. `gh api --cache` sends no such header, so the pass-through reads
  that off its arguments.
- **Only what can open a debug block is held back** (`Reader::may_open_debug_output`). A prompt
  has no newline, and its reader is waiting.
- **The wait for a pipe to close is short (`capture::DRAIN`), and a slow reader is not that.** A caller still
  reading what `gh` said is waited for; a process `gh` left behind is not.
- **A capture is its starter's, by pid** (`Handover`). Everything under `gh` inherits the
  marker, and a `gh` an extension runs is a call of its own, told no debug output.
- **A label is said where it is known**: `usage::running` at each library operation that can
  reach the host, `usage::about` beside each `for_repo`, or where the branch is known for one
  that is handed only a commit (`base_merge`). A new one of either says its own, or its calls
  are recorded under nothing; `tests/e2e/request_labels.rs` holds each to its records.

## The usage store is compacted by whoever records next

`src/usage/compact.rs` is `onevcs usage compact`; the amendment in `docs/contract.md` is its
retention and its file. Five things are easy to undo.

- **Recorders and readers take no lock, so the order of the steps is what is safe**: the
  compressed hour appears in one rename, and only then does the plain one go. `read()` prefers
  the compressed one, and `record()` left the file alone an hour earlier.
- **A started compaction is stamped before it is spawned.** A store that cannot be written, or
  a compaction that fails each time, would otherwise start one at every request. The stamp is
  read and written under `compaction.json.lock`, only ever tried for by a recorder, so that of two
  that find one due at once one starts it.
- **It is started in the store's directory, in a process group of its own.** In its caller's it
  would hold a worktree a session is about to close, and end with its caller's group.
- **Only a program named `onevcs` starts one.** A program linking this library would be run with
  a command it does not have.
- **Nothing is summarised.** The report answers from raw records, and what is past retention is
  answered as gone even before it is deleted (`select::Store` in `crates/onevcs-usage-report`).

Its journeys are the `compaction_` ones of `tests/e2e/usage_store.rs`, a tier of their own. The
Linux ones stop the real binary at one system call with a preloaded library
(`usage_store/held.rs`), so an overlap is arranged and never timed. And
`says_the_same_once_compacted` holds a report case to its answer over compressed hours: a new
past-window case calls `reported`, which asks both.

## Everything durable lives under one state root

`ONEVCS_HOME` (otherwise `~/.onevcs`) holds the registry document, the advisory
locks and merge-queue state, the per-session workspaces — each identity's `runs/`
and its `pool/` of warm slots — the conventional `rules.yml`, `releases.yml` and
`workspaces.yml`, and the event streams with their artifacts. A journey points it at a
scratch directory, which is what lets the suite drive the real binary without
touching an operator's own state.

The other environment seams exist for the same reason and nothing else: `ONEVCS_GH`
names the program that answers as `gh`, `ONEVCS_CHECK_SOURCE` narrows which of the
host's check sources may be consulted (`auto`, `status-checks`, `actions`),
`ONEVCS_POOL` and `ONEVCS_OVERFLOW` override one process's pool placement and
admission (never the pool's size on disk), and the bounds
(`ONEVCS_GIT_TIMEOUT`, `ONEVCS_GIT_HOOK_TIMEOUT`, `ONEVCS_LOCK_TIMEOUT_SECONDS`,
`ONEVCS_CHECKS_TIMEOUT_SECONDS`, `ONEVCS_CHECKS_POLL_SECONDS`) are operator knobs a
journey turns down so a bound can be *proved* rather than waited out. `ONEVCS_DECISION_RECORD=off` stops the decision record reusing or writing, which is how journeys counting what a read derives see the derivation; `ONEVCS_DECISION_DIAGNOSTICS=<file>` appends the read's own account of what it re-derived.

## Four rules that are easy to break quietly

- **git's own version is not pinned, so behaviour that varies by it is a bug.**
  CI runs a git years newer than most workstations, and it does more on its own
  than an older one: from 2.49 a plain `fetch` recreates a missing
  `origin/HEAD`. Any answer this crate derives must come from what it asked git
  for, never from housekeeping a newer git happens to perform — otherwise the
  journey that pins it passes on one machine and fails on the other.
- **Emitting an event cannot fail a command.** The stream is the record of what
  happened, and a publication that reached its base is not undone by the record of
  it failing to be written. A failed write says so on stderr.
- **A caller-supplied identifier is checked before it names a file.** A session
  token and an artifact id both arrive from outside and both are joined under the
  state root; `ids::is_safe_name` is where that is rejected.
- **A provenance trailer is written and read under one prefix, and the crate knows
  no particular value of it.** Every reader takes the `provenance::Trailers` the
  writer used — an asymmetry here is silent, and its cost is an incomplete branch
  published as complete. That is also why a marker under an *unconfigured* prefix
  is refused rather than ignored: `provenance::unrecognized` matches the marker's
  own shape, never a particular consumer's spelling, and `recoverable`,
  `integrate`, and `recover` each name what they found. Special-casing a prefix
  value would be this crate learning a consumer's vocabulary, which it must not.


## Repository-declared pool maintenance

<!-- llmlint: ignore-block[agents_md_durable_and_terse, no_redundant_instruction_pointers] This task explicitly requires the subtree summary of the onevcs.toml schema, resolution, report fields and read verb here; the fact-presence drift gate ties it to docs/contract.md. The manager approved this narrow exception after the required terse guidance was still refused. -->
Keep [the contract](../../docs/contract.md) as the full statement; validate with `onevcs pool declaration PATH [--json]`.
`onevcs.toml` has `schema_version = 1`, optional `[pool.maintain]`, required non-empty `command` argv/program,
and optional `timeout` (`Span`, default `30m`); refuse unknown version-1 keys and ignore later schemas' unknown keys.
Read the publication checkout on its base branch, never a slot or session; resolve repository → host rule/default → none.
Unreadable runs nothing and blocks fallback; onevcs has no default command. Example: `["scripts/maintain-slot.sh"]`.
Keep `PoolStatus.maintenance`'s source and `IdentityOutcome::MaintenanceUnreadable` visible to readers.
`SlotOutcome::Ran.disk` holds `before_bytes`/`after_bytes`: allocated blocks, each inode once, no symlink followed, inside the claim.
Measurement failures warn and leave disk null without changing command outcomes; `duration_ms` is command time alone.
The human line appends `, worktree <before> → <after>` in sweep's byte format; never teach maintenance a build tool's layout.
<!-- llmlint: ignore-end[agents_md_durable_and_terse, no_redundant_instruction_pointers] -->
