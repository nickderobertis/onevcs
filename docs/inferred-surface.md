# What the contract left to inference

The approved contract names every public item this crate exposes, but it does not
spell every field of every type it names. Where a shape had to be
chosen to make the contract compile, it is recorded here — so a reviewer can see
exactly which lines are approved and which are an inference waiting to be
confirmed, and so the next task extends this record instead of inventing again.

Nothing here is a licence to add a public item the contract does not name. When
one of these turns out to be wrong, it is corrected as a contract amendment, not
quietly in passing.

## Types the contract names but does not lay out

| Type | Inferred shape | Why |
| --- | --- | --- |
| `Identity` | `origin`, `gate` | The contract says the registry is "v5 = ai-orchestrator's v4 identities/checkouts + rules reference", so the identity record began as v4's, field for field. Two of those fields — `workflow` and `repo_type` — are withdrawn: both were inferred at registration from whether the origin had a host, settable by nothing afterwards, and consulted where the resolved publication policy should have been (the merge train's gate, the merge-path coverage verdict, and the handoff naming the verb for a complete branch). Every one of those reads the rules file's `publication` now, and the review requirement is its `approvals`. Their removal is registry version **6**, one past the `v5` the contract names: a document at 2–5 is migrated on its first read, dropping exactly those two keys from each identity and keeping every other key beyond the shape, so an old host follows its configured policy and stops carrying the inference. The identity *key* is not a field: it is the normalized origin, which is the map key in the document. |
| `Checkout` | `path`, `identity` | v4's checkout record. |
| `Registry` | `version`, `identities`, `checkouts`, `rules` | v4's document plus the rules reference the contract adds, written at version 6 since the two inferred identity fields were withdrawn (the `Identity` row above). `rules` is optional: absent means the built-in default policy. |
| `SessionRequest` | `repo`, `branch`, `base`, `execution_checkout` | Exactly the operands and options `onevcs session open` takes. What each of `branch` and `base` *means* is inferred too, and is open question 12 below. |
| `SessionToken` | newtype over `String` | Opaque by design; the CLI takes and prints it as text. |
| `Provenance` | `complete` / `incomplete-step` | The contract's ported invariant, "dirty adoption -> incomplete-step commit", gives the two cases, and `commit-preserved` carries "provenance kind". |
| `PreservedBranch` | `branch`, `base`, `provenance`, `change_url`, `change_base` | The last two are named explicitly as the host-neutral stack metadata; the first three are what `preserve` must return to be usable. |
| `Scope` | `all` / `repo(String)` | `recoverable` is documented both across every registered identity and for one repository (`onevcs recover BRANCH --repo PATH`). |
| `Recoverable` | `identity`, `branch`, `checkout`, `landed`, `stopped_because`, `recover_command`, `held_by`, `net_negative`, `on_origin`, `retirement` | What a "recoverable" view has to answer: where the work is, whether the work reached its base, why its workstream stopped, and the exact command that lands it. `landed`, `held_by`, and `net_negative` are what make "the exact command" true of the branch as well as of the argv, and each is recorded below. `on_origin` is the one field that changes nothing about the command: it says the work would survive this host going away, which is what `onevcs preserve` puts there. `retirement` is the branch's classification for being deleted, made from records and local refs alone; the retirement amendment in `docs/contract.md` is its one source. |
| `ChangeSpec` | `head`, `base`, `title`, `body`, `draft`, `draft_awaiting_checks` | `open_change` must say what to open from, into what, and under what title — `--title` is a `publish` option. `body` is optional so the host's own template applies when nothing is supplied. `draft` came with the draft amendment and asks the host for one thing: open it as a draft. The whole reason travels rather than a flag, because a host that could not be handed one would have to be trusted to have been told separately — but nothing of it is written *at* the host beyond `--draft`, which is the ruling recorded on `PublishRequest` above. `draft_awaiting_checks` came with the draft-lifecycle amendment: the draft a publication asks for while its required checks run, when its caller asked for none — a flag beside `draft` rather than a third `DraftReason`, because nobody gave a reason for it. |
| `MergeOutcome` | `merged(Sha)` / `queued` / `open` | The three ways `publish` exits 0, plus the `merge-queued` / `merge-completed` events. |
| `Check.status` / `Check.conclusion` | `String` / `Option<String>` | See the open question below. |
| `ArtifactRef.kind` | `String` | The contract shows only `log` and names no closed set. |
| `GitHub` | `{ repo }` | The contract names the implementation ("impl now: GitHub (via `gh`)") and lays out no shape for it. Every method it has is addressed to one repository, and the trait's methods do not carry one, so the implementation holds it. |
| `Git` | a unit struct | Nothing it does is per-instance: the registry, the workspaces, and the locks are all under the one state root, so two callers see the same host whether or not they share a value. |

## Types the contract implies but does not name

Two exist because a named item could not be written without them:

- **`Policy`** — the object under `default:` in the rules file, and the shape a
  rule resolves to. A `Rule`'s two policy fields are each optional (the second
  rule in the contract's own fixture omits `approvals`); a `Policy`'s are not.
- **`Approvals`** — `required` / `none`, the values of the rules file's
  `approvals:` key.

There was a third. `Gate` and `GateKind` spelled the contract's `gate:` key, and
the amendment that made the repository's own merge path the only verifier removed
the key, the types, and the tier behind them. Schema version 3 has no such field;
versions 1 and 2 accept one and drop it, saying once which file it came out of.

`MergePolicy` is deliberately *not* duplicated: the rules file's `publication:`
key and `RemoteHost::merge`'s `policy` argument list the same four values, so they
are one type. `--policy` and the rules file are held to the same spelling by the
contract suite.

## Reaching the two interfaces: what the contract declares but does not route

The contract declares `Vcs` and `RemoteHost` "with a trait seam" and names `Git`
and `GitHub` as the implementations there are now. It says nothing about how a run
*reaches* either — and for a while nothing did: every call site named the concrete
type, so a second implementation could not be supplied to the interface it
satisfied. Three items exist to close that, and each is the smallest thing that
could:

- **`Hosting`** — `fn for_repo(&self, slug: &str) -> Result<Box<dyn RemoteHost>>`.
  A host is addressed at a repository, not at an installation: every `gh`
  invocation carries a slug, and `RemoteHost`'s own methods carry none. So what a
  caller supplies is the factory rather than one host, and `GitHub::new` stays the
  only way a `GitHub` is constructed.
  It gained one defaulted method, `ask_together`, with the section on several
  repositories at the end of this record.
- **`Providers<'a>`** — `{ vcs: &'a dyn Vcs, hosting: &'a dyn Hosting }`, plus
  `Providers::real()` for `Git` + GitHub. Borrowed rather than owned, because what
  a supplied implementation recorded is what a caller wants to read afterwards.
  The GitHub factory behind `real()` is deliberately *not* public: a caller mixing
  a real GitHub into a run whose repository side is not git is asking for a
  combination neither half was written for, and exporting it would be a public item
  with no use.
- **`run_with(&Cli, Providers)`** — `run` is this with `Providers::real()`, so the
  contract's `run` is unchanged in signature and in behaviour.

One consequence worth stating plainly, because it is what the seam does *not*
reach:

- **A non-GitHub hosted origin still answers `NotImplemented`.** The slug a change
  request is opened against is derived from a `github.com/...` identity key, and
  that derivation is upstream of the factory. So supplying a `Hosting` does not
  make a GitLab origin publishable; it makes GitHub's *behaviour* replaceable.
  Routing a second host vocabulary through the seam is the next question, not this
  one.

**`RemoteHost::required_checks_on` is an approved amendment, written into
`docs/contract.md`** — the method, its `RequiredChecks` answer, and the
`ProtectionSource` an answer names as unconsulted — and held to the code by
`the_amendment_declares_the_required_checks_read_and_defaults_it_to_a_refusal` in
`tests/contract.rs`. What is recorded here is only why the shape is what it is. It
exists so `onevcs repos --audit-gates` can name each required check per identity
through the seam every other host question goes through; it is defaulted to
`NotImplemented` exactly as `merged_at`, `ready_for_review`, and `is_draft` are, so an
implementation written against the earlier surface still compiles and the audit
reports the list as *unreadable* for it rather than as empty. The answer carries
which protection source could not be read rather than only a set, because GitHub
protects a branch two ways and a fine-grained token is refused the second on every
repository: an empty set that one source contributed to is not "requires nothing",
and a consumer deleting its own cached list must be able to tell the two apart.

**`RemoteHost::describe_change` and `RemoteHost::change_description` are an approved
amendment, written into `docs/contract.md`** beside the three session-change calls
they serve, and held to the code by
`the_amendment_declares_the_session_change_surface_and_defaults_the_two_host_methods`
in `tests/contract.rs`. Recorded here is only why the shape is what it is. The write
takes the title as an `Option<&str>` and the body as a `&str` rather than a
`ChangeDescription`, because the `Subject` rule on a title is publication's and is
applied where the description is composed — a host is handed the bytes it will
write, and a second check of them at the seam would be a restatement. The read
answers a `Description` of two plain strings rather than a `SessionChange`, because
a host holds a title and a body and nothing else about the description: the URL, the
id, the base, and the draft state come from the change request the read was asked
about and from `is_draft`, and a type that had the host repeat them would let the
two answers disagree.

**A publication's repository side used to be git rather than `Vcs`, and no longer
is.** The five methods covered identities, sessions, preserved work, and recovery,
while the work `onevcs publish` does — fetch, merge, squash, push — sat beneath
them in a private module, reached from a private on-disk session record only `Git`
wrote. That is why a session a supplied implementation opened was refused by
`publish` and by `session close`. The widening that closes it is an approved
amendment, written into `docs/contract.md`: `Vcs` owns the session record, closing
a session, and publishing one, so a provider-opened session is a first-class
session everywhere. What is *inferred* here is only the shape of the four types
that widening needs, and each is the smallest thing that could answer the question
it exists for. The declarations themselves live in `docs/contract.md` and are held
to the code by `the_amendment_declares_the_types_the_widened_seam_gained` in
`tests/contract.rs`; the column below records only *why* each shape was chosen,
which is what this file is for. The one row that names a field list a consumer
reads before it builds anything — `PublishRequest` — is reconciled with the type
itself by `the_inferred_surface_row_lists_the_fields_publish_request_actually_has`
beside it, so the rationale cannot come to describe options the request does not
take.

<!-- llmlint: ignore[contracts_have_one_source_or_a_drift_gate] the table below is a
reviewer's record of which lines are approved and which are an inference, not a second
declaration of them: the authoritative one is the amendment in docs/contract.md, and the
suite reconciles that with the types. Gating a rationale column would hold the reasons to
the code rather than the shapes, and the pre-existing rows above have the same character
for the same reason. -->

| Type | Inferred shape | Why |
| --- | --- | --- |
| `SessionRecord` | `session`, `identity`, `lifecycle`, `provenance`, `retried_by` | What every command that takes a token needed off the private record and could not derive from a `Session`: which repository it belongs to, whether it is still open, and whether its branch carries an incomplete-step marker. `retried_by` is the fifth and arrived later: a branch outlives the run that cut it, so two records can hold one name, and this is the only thing that says which of them the work went on in. A `SessionToken` rather than a whole record, because that is what the rest of this surface takes. |
| `PublishRequest` | `policy`, `title`, `body`, `draft`, `term_scope`, `defer_checks`, `adopt` | Exactly the options a publication takes beyond the token — the first three are what `onevcs publish` accepts, and `draft` is what `--draft` composes for the held kind and the library's alone for the release-awaiting kind. `title` is a `Subject` rather than a `String`: a publication commits and merges before it composes a message, so the check has to be in the conversion that builds the request rather than where the message is composed. `body` is a plain `String` for the opposite reason — a host places no shape on prose, so there is nothing for a conversion to check and an unusable body does not exist. `draft` is a `DraftReason` rather than a flag and a sentence: it is one of two kinds, and for the release-awaiting kind what decides when the draft is lifted is which release is awaited, and a consumer that had to parse that back out of prose is the defect `PublishOutcome` already exists because of. The held kind *is* a sentence, because the session holding it is what decides when it is lifted, and the `kind` tag is what tells a consumer which it is reading. `term_scope` came with the public-boundary amendment in `docs/contract.md`: which private repositories the boundary check derives its terms from should the destination be public — omitted on the wire when it is the default, every registered private one. `defer_checks` and `adopt` came with the landings amendment: a publication into a draft held for review that asks the host nothing, and the change request it pushes into — both omitted on the wire when unset, so a request written before them reads and writes as it did. |
| `Publication` | `session`, `branch`, `policy`, `outcome` | What a caller journals about a publication: which session and branch, the policy it was actually taken under (after the rules file and any narrowing), and what happened. |
| `PublishOutcome` | `merged` / `change-open` / `change-draft` / `change-review-draft` / `change-review-draft-unchecked` / `queued` / `nothing-to-publish` / `failed` | The endings the CLI printed as prose, plus the failure it printed to stderr and reported as an exit code. The shape column beside this is the list, and `the_inferred_surface_row_lists_every_ending_publish_outcome_actually_has` holds it to the type — so the endings are counted in one place, by the suite, rather than restated as a number here that an amendment can leave behind. `Retention` is on the failure because the branch is the only record of the work, and whether it survived is the first thing a caller asks. `change-draft` came with the draft amendment and is deliberately not a shade of `change-open`: the two differ in whether the change can land, which is the one thing a caller acts on. `change-review-draft` came with the draft-lifecycle amendment: green, and kept a draft for its own user's review, which is neither a change held back by a reason nor one already asking the team for review. |

**A host's checks used to be a bare `Vec<Check>`, and no longer are.** The
credential decides which of GitHub's check sources can be read at all, and one
credential class — the fine-grained personal access token — can read none of the
ones the rollup is built from, whatever it is scoped to. So *where the answer came
from* is part of the answer, and that widening is an approved amendment written into
`docs/contract.md` and held to the code by
`the_amendment_declares_what_a_hosts_checks_say_about_where_they_came_from` in
`tests/contract.rs`. What is inferred here is only the shape:

| Type | Inferred shape | Why |
| --- | --- | --- |
| `ChangeChecks` | `checks`, `sources` | The list the contract already named, plus the one thing a caller cannot recover from it: which sources it is the list *of*. A field on `Check` would not answer it — an empty answer has no check to carry the source, and "GitHub Actions reported nothing" and "nothing was readable" are the two things that must never look alike. |
| `CheckSource` | `status-checks` / `actions` / `branch-rules` | Not a vocabulary this crate invented: they are the three endpoints an answer can be assembled from, and the third is separate because which checks *block* is a different question from what the checks are, answered by a different endpoint with a different reach. |

Deliberately *not* added: a `Check.source`, a source on the `change-check` event, and
a public constant for `ONEVCS_CHECK_SOURCE`. The first is the field above; the second
would make an event stream differ by credential, which is what `honesty.rs` compares
two backends on; the third is an operator knob like the timeouts beside it, and none
of those is a public item either.

Every type reachable from a supplied implementation's state also gained
`Deserialize` beside its `Serialize` — `Session`, `SessionToken`, `Provenance`,
`PreservedBranch`, `Recoverable`, `Scope`, `SessionRequest`, `ChangeRequest`,
`ChangeId`, `Sha`, `Check`, `ChangeSpec`, and `MergeOutcome`. Reading a state back
is what makes a scenario something a test can write down, and `onepipeline` had
already recorded the two it could not read (`SessionToken`, `MergeOutcome`) as
mirrors waiting to be deleted.

**The holder view existed and could not be reached, and now is a library call.**
`onevcs session holders` had rendered it since the first release, from a private
type over a private record read by a private function — so the only consumer that
wanted it had to spawn the binary and parse what it printed, which for that consumer
is the thing it composes libraries to avoid. The widening is an approved amendment
in `docs/contract.md`, held to the code by
`the_amendment_declares_the_holder_enumeration_and_the_shape_it_answers` in
`tests/contract.rs`. The shapes were not chosen here — they are what the command
already printed — so what this record holds is why the surface is drawn where it is:

| Item | Shape | Why |
| --- | --- | --- |
| `SessionHolder` | `token`, `identity`, `branch`, `worktree`, `owner_pid`, `state`, `liveness` | Field for field what `--json` printed, so the two surfaces cannot diverge and a consumer can parse the command's output into the type. `token` is a `SessionToken` rather than the `String` the private type carried: it is the value the rest of the surface takes, and its `transparent` serialization leaves the JSON identical. |
| `Liveness` | `live` / `stale` | Reported rather than derived. A caller holding `owner_pid` cannot answer it — pids are reused, so a later process wearing a dead session's number reads as its owner — and the creation identity that settles it is on the private record. `as_str` is public with it so a caller renders the words the command does rather than inventing a second spelling. |
| `session_holders(repo)` | `&str` in, `Vec<SessionHolder>` out | The command's operand and its output. It takes no `Providers`: the holders are the records under this host's state root, so there is nothing here for a supplied implementation to answer. |
| `session_holders_of(repos)` | `&[&str]` in, `Vec<Result<Vec<SessionHolder>>>` out | The same question about several repositories, for a caller about to launch into all of them. One entry for each name, in the order given, each what `session_holders` answers for it — that call is this one for a single name. The session records, the index of the event streams and the process table are each read at most once a call, so what it costs does not grow with the repositories named or with the sessions whose owner has gone. A name that does not resolve, or a repository whose checkouts cannot be read, is an `Err` in its own entry; what every answer rests on, such as the records, is an `Err` in each. There is no command for it. |

**A row that offers a command has to say when the command must not be run.** The
inferred shape above was a row and a verb, and for two releases that was read as "this
is ready to land" — so `recoverable` offered a paste-ready `publish-branch` for a branch
a live session was still committing to (four more commits followed the row), and for two
branches that would have stripped hundreds of lines. Neither is a wrong *row*: the work
is real and the verb is right. What was missing is the part of the answer that says
whether to run it now, so two optional fields carry it, and both are omitted when they
say nothing — a consumer that predates them reads the document it always read.

| Item | Shape | Why |
| --- | --- | --- |
| `Recoverable.held_by` | `Option<HeldBy>` | Present is the whole answer: the work has not stopped. Excluding the row instead would hide live work from the one report that lists work nobody has, which is the failure this report exists for. |
| `HeldBy` | `token: Option<SessionToken>`, `worktree`, `holding` | The token because acting on it means waiting for that session or closing it by name, and the worktree — absolute — because that is where the work is being made. The token is `None`, written as `null` rather than omitted, exactly when `holding` is `publication-running`: a branch-keyed publication is made under no session, so there is no token to name, and its `worktree` is that publication's own workspace. |
| `Holding` | `owner-running` / `run-root-occupied` / `publication-running` | Reported rather than derived, and three values because they are true at different times: a consumer holding a `Session` keeps the process that opened it (which is `Liveness::Live`), while the CLI takes an occupancy lease per command and outlives none of them, so what says a command is in there *now* is the lease. `publication-running` is the third: `publish-branch` and `recover` publish a branch no session holds, and each holds a branch-scoped occupancy lease from before its first fetch until after its last event, released however it ends — a publisher that dies is read as not running by the same lock probe a stale run-root lease is. `because` is public with it so a caller renders the crate's own clause rather than inventing a second one. |
| `Recoverable.net_negative` | `Option<NetNegative>` | Marked, never excluded: a branch that deletes far more than it adds may be exactly right, and this report is not the thing that decides. Present only when it is net-negative, so absence is the other answer rather than a number a consumer has to compare. |
| `NetNegative` | a `LineChange` that removes more than it adds | The mark and its evidence are one value, so a row cannot carry a count saying the opposite of the field it is in, and the rule lives in one place rather than at the site that measures a branch and at every consumer reading one back. It serializes as the `LineChange` it holds, so `--json` carries the two counts either way, and a document naming a count that is not net-negative is refused where it is read. |
| `LineChange` | `added`, `removed` | Counted from the commit the branch forked from, because that is what the branch did; against a base that has moved on, every line the base gained would read as a line the branch removed and never touched. |
| `Recoverable.on_origin` | `Option<OnOrigin>` | The third mark, and the one that is not a warning: `onevcs preserve` put this branch on its identity's origin, so the work outlives the host. Marked rather than acted on — the row keeps the `recover_command` it always had, because being on the origin under its own name is not being published — and absent for every branch nothing preserved, which is every row a consumer that predates the field reads. |
| `OnOrigin` | `remote`, `commit` | Both halves or neither: a remote with no commit does not say whether *this* work is there, and a commit with no remote does not say where. Non-optional inside the value for that reason, so a row saying the branch is on its origin cannot say where without saying at what. |

**Reading a session's events takes a filter, and the grammar was approved rather
than inferred.** The matcher fields, what conjoins, and which of `include` and
`exclude` wins are fixed across `onevcs`, `oneagentgraph`, and `onepipeline` and are
written into `docs/contract.md`, held to the code by
`the_amendment_declares_the_filter_a_stream_is_read_through` in `tests/contract.rs`.
What is inferred here is only how this crate spells it:

| Item | Shape | Why |
| --- | --- | --- |
| `EventMatcher` | `onemessagebus`'s `Matcher` over this crate's own `Vocabulary` | `source` and `kind` on the matcher, and `phase` with the five reserved labels in its `fields`, every one `Option` — "unset asks nothing", which is what the grammar says each field means. A named type rather than a map is what lets a consumer build a filter as a value. Adopted from the bus rather than inferred here; the shape it had before was flat. |
| `EventFilter::parse` | `&str` in, `Result<Self, FilterError>` out | The bus's entry point, re-exported with the type. It reads YAML, which is the language the grammar is written in and a superset of the JSON the CLI takes inline, so both forms are one parser. The CLI turns its refusal into this crate's `Invalid`, exit 2. |
| `Deserialize for EventFilter` | the bus's, refusing an undeclared field by name | A filter embedded in a consumer's own configuration is refused by the same derive `parse` reads through. `parse` alone goes on to refuse a matcher naming no field or an empty one. |
| `--filter SPEC` | inline when it opens with `{`, a path otherwise | Decided by the text rather than by whether a file happens to exist, so what an invocation means does not change with the directory it runs in. The grammar's document is a mapping, so the two forms cannot collide. |
| `Phase::of` | the `PhaseOf` trait, implemented for `Phase`: `EventKind` in, `Option<Phase>` out | The mapping the amendment's table states, answerable because a kind decides its own phase — except for `push`, whose phase is a fact about the branch it updated. `None` is that one kind saying so, rather than a total function that would have to invent an answer for it. Public because a consumer merging several sources reads envelopes an older producer wrote, which carry no `phase` at all. A trait because `Phase` is declared in `vocabulary.rs` beside the rest of the wire words while the mapping is a fact about `event.rs`'s kinds; it stayed a trait when `Phase` came home, because `PhaseOf` is the name every consumer already imports and an inherent method would be a second spelling of one call. |
| `Phase::as_str` and `Phase::every` | the wire word, and the four in order | Both already reachable through `Serialize`; they exist for the two places a phase is *rendered* rather than serialized — a refusal listing which phases a session has, and a consumer's own log line. `as_str` and the serialized spelling are held together in `tests/contract.rs`. |

Deliberately *not* public: `EventKind::wire`, the kebab-case spelling a `kind` glob
is matched against — it is `Serialize`'s answer, reachable that way already, and
`the_wire_spelling_of_every_kind_is_the_one_a_filter_matches` holds the two
together. Nor is there an `EventFilter` on `Stream`, the writing half: filtering
what a producer *records* is a different decision from filtering what a consumer
reads, and the stream is the record of what happened.

**A retry link is followed, never fallen back from.** Which session answers for a
branch is a question `status`, `release status`, and `recoverable` each ask, and
they ask it through one reader so a row that said `no` in one and `unknown` in the
other cannot exist. Three shapes are refused where a link is *written* — a target
this host has no record of, one belonging to another identity, and one that closes
a cycle — and a chain that is nevertheless unfollowable answers `unknown`:

| Item | Shape | Why |
| --- | --- | --- |
| `workspace::newest` | a `Record`, or a sentence saying why not | Not a `Result<_, Error>`: an unfollowable chain is not a command that failed, it is a question with no answer, and the sentence is what a report puts in its notes. Answering with the last record that still read would be answering from a session something superseded — the exact wrong answer the link exists to prevent. |
| a superseded copy | reported as holding the branch, excluded from deciding it | Where the branch *is* and what became of it are two questions. A run clone left where its run stopped is still a place the name exists; what it holds is the work that was taken over. |

Deliberately *not* public: `workspace::Record` and `workspace::all`, which are the
whole durable record — the run root, the per-session clone, the two checkouts, and a
schema version this build refuses to read at any other value. Exporting them would
commit this crate to a private on-disk layout as a public type. `SessionHolder` is
the projection of it that answers the question, and `Ref`, `Token`, `ProcessStart`,
and `RECORD_VERSION` stay behind it for the same reason.

## The command surface, where a branch state had no verb

The contract's usage block gives a branch three ways to reach its base and leaves
one state with none. `publish` takes a session token; `integrate` lands a branch on
a **local** base and refuses an identity whose resolved publication policy is not
`local-direct` (it used to refuse on the two withdrawn identity fields, which every
hosted origin failed); `recover` publishes *interrupted* work and refuses a branch
carrying no unattested marker. A complete, unpublished branch whose session is gone
is therefore refused by both under any change-request policy — which, under the
built-in default, is every finished branch of every hosted repository, whose only
remaining exit was raw `git push` plus `gh pr create`.

The verb that answers it is **not in the approved text**, and the approved text is
never edited, so it is recorded here as an inference awaiting confirmation:

```
onevcs publish-branch BRANCH --repo PATH [--title T] [--body TEXT] [--body-file PATH] [--policy P]
onevcs recover BRANCH --repo PATH [--title T] [--body TEXT] [--body-file PATH]
onevcs status REF [--json]
onevcs import BRANCH --repo PATH [--from SOURCE] [--as NAME]
```

`tests/contract.rs` reads this block beside the contract's own and holds the parser
to the two together — the same equality as before, over both documents, so a command
the parser has that neither writes down still fails the gate, and so does one either
writes down that the parser does not have. `tests/e2e/support.rs` reads both for the
same reason.

| Item | Inferred shape | Why |
| --- | --- | --- |
| `publish-branch BRANCH --repo PATH` | the operands `recover` already takes | It is the same question asked of a different provenance, so it is reached the same way: a branch by name, and a checkout that resolves the identity. Anything else would be a second way to say the same thing. |
| `--policy P` | the option `publish` takes, under the same rule | The policy comes from the identity's rules; a per-run one may narrow it and never widen it past requiring approvals, which is `MergePolicy::narrow` rather than a second rule. |
| `--title T` on both verbs | the `Subject` an explicit title has always been | `publish` has taken one since the contract was written, and the refusal it answers — no commit subject fits — is reachable from a preserved branch too, where the alternative is rewriting a commit on work that was interrupted. |
| `--body TEXT` and `--body-file PATH` on both verbs | the pair `publish` takes, refused together by the same boundary | A body is drafted by whatever knew what the change was for, and which verb happened to land the branch is no reason for the change request to describe itself differently — an operator resuming a preserved branch reads the same empty pull request either way. Both spellings are representable so `app::explicit_body` can refuse the pair by name, and its refusal names the verb and operands the caller typed rather than `publish`'s. Nothing is composed when neither is given: the change request opens with no body, as it does today. |
| the answer | the same `PublishOutcome` and exit codes as `recover` | It is a second caller of the branch-keyed publication path, not a second publication. `recover` and `publish-branch` share one implementation of locate, clone, worktree, base-merge, and publish; provenance is the whole of what separates them. |

No public library item is added: `publish::run` was already branch-keyed, and both
verbs are private modules behind it. What the CLI gains is the verb and four options.

**The body options depart from a sentence in the approved text**, which says that
neither branch-keyed verb takes a body because both are "reached by an operator
naming a branch, not by a caller that drafted a body". That premise stopped being
true: a caller now drafts bodies out of band and hands one to whichever verb lands
the branch, and the branch-keyed verbs are how most branches on this host land —
so the sentence's own reasoning, that the option belongs where there is something
to pass, is what puts it on all three verbs. The approved text is committed
verbatim and is not edited, so the departure is recorded here and in the open
question below; `PublishRequest` and the publication path are untouched, because
both already carry a body.

## Two more the contract does not name: reading, and ref plumbing

The same gap one step earlier. Every operation is supposed to go through `onevcs`
rather than through raw `git` and `gh`, and two questions had no verb at all — so an
agent that needed either answered it outside this boundary, which is the thing the
boundary exists to prevent.

- **Nothing answered "what became of this work".** `recoverable` answers what is
  *unpublished*. Nothing answered what was *proposed*, whether it *landed*, or how
  its checks went, so a dispatched worker ran `gh pr list` and a planner ran
  `gh pr checks` and `gh run view --log-failed`. Worse, the missing landed/unlanded
  answer produced a wrong conclusion: a change that had already squash-merged to
  `main` was reported as unpublished, because the only evidence consulted was the
  absence of an open pull request. `recoverable` was not blind to it — `vcs::collect`
  reads run clones and excludes a branch whose content the base already carries —
  but the *exclusion reason* was legible nowhere, so landed, still-held-by-a-live-
  session, and genuinely-preserved all read as silence.
- **Nothing made preserved work reachable.** Getting a branch out of a run clone and
  into a checkout a new run could clone took `git fetch <src> <branch>:<branch>`, and
  giving preserved work a name a fresh pin could safely take took
  `git branch preserved/<name> <branch>`. Both are ref plumbing over an identity's
  own checkouts, which belongs to the tool that owns the identity.

Neither verb adds a public library item: both are private modules, and what the CLI
gains is the two verbs and their options. Both names are **fixed** — a later node
wraps them in `just` recipes by name and gates on every subcommand this repository's
prose names existing in the pinned CLI's `--help`, so a rename breaks that node by
construction.

**`status --json` is a versioned object, and its bytes are checked in.** The report
leaves the process and is read by whoever consumes the command, which makes it the
same kind of thing as the registry document and the rules file: it declares its own
shape rather than leaving a consumer to infer one from which keys it can find.

The report's schema version is `13`, and it is deliberately not a migration boundary
— nothing in this build reads a report back, so the number is what a **consumer**
branches on and there is no older shape here to read. Version 2 is
`publication.landed` and the eighth `publication.state`, both recorded below.
Version 3 is the rules gate going away: `identity.gate` was the rules file's
`gate:`, which no schema has any more, and the top-level `gate` was the last verdict
a gate this crate ran had recorded, which it re-expresses as `merge_path` — the same
question asked of the verifier that actually rules on a change.
Version 4 is `publication.draft`, the readback of the draft amendment's record.
Version 5 is the fourth landing answer and the ninth `publication.state`:
`publication.landed` may say `in-part`, and `state` the `landed-in-part` derived from
it, for a branch whose landing a record found and whose commits have gone on past it.
Version 6 is `identity.workflow` and `identity.repo_type` going away: both were the
registry's inferences from whether the origin had a host, and every decision they
made is the resolved publication policy's, which the report carries as
`publication.merge_policy` beside the `identity.approvals` that carries the review
requirement — `local-direct` is the local landing, and the three change-request
policies are the hosted one.
Version 7 is the held draft: `publication.draft` gains the reason's `kind`
(`awaiting-release` or `held`), because a draft is held for one of two reasons now
and a consumer routes on which; `publication.held_as_draft` is what the *host* says
stands, where it could be asked, beside what this host's record says holds it; and
`publication.described` is the last `change-described` on the stream — when, the
artifact the body is readable under, and the title where the description replaced
it — because that write is the one write to a change request's prose after it
exists, and nothing else records it for a person.
Version 8 is `branch.on_origin`: where `onevcs preserve` put this branch on its
identity's origin, and the commit the origin carries it at, read back from the
`branch-preserved` record. It is on the *branch* section rather than the publication's
because it is a fact about where the branch is and not about what was proposed for it —
a preserved branch is unpublished, and `publication.state` says so beside it — and the
human rendering names it either way, because the question a reader of a shutting-down
host asks is whether the work would survive the machine going away, and silence reads as
"yes" as readily as "no".
Version 9 is `retired`: the readback of the `branch-retired` record of a branch nothing on
this host holds any more — its class, the proof it was retired on, which verb or moment
acted, the mode, when, and the tip it was deleted at. A branch retired `retirable` reads
as landed, with `landed.evidence.tier` `retired` naming that proof, because a proof that
it held nothing beyond its base answers whether its work is there; the human rendering
prints a `retired:` line. Omitted for a branch nobody retired, and for a name re-cut
since, whose old retirement says nothing about the work it holds now.
Version 10 is the draft lifecycle's two readings. Every row of `checks.checks` carries
`state` — `passed`, `failed`, `skipped`, `pending` or `no-verdict`, which is
`Check::state()` — so a skipped check reads as skipped beside the host's raw `status`
and `conclusion` rather than as whatever a reader made of the conclusion, and the human
rendering prints the state as each row's second column. And `publication.draft` may be
`{"kind": "awaiting-checks"}`: the draft a publication opened while its required checks
run, which carries no reason because nobody asked for it.
Version 11 is a `retired` whose `class` may be `keep` and whose `mode` may be `discard`:
a branch `onevcs reclaim --discard` deleted while it still held work nothing landed. No
key moved, and the version moves anyway, because a reader that took any `retired` for a
landing would read a discarded branch as landed, which it never is — only `retirable`
reads as landed, and the human `retired:` line says `discarded, its work never landed`.
Version 12 is `branch.stack_base`: for a stack base, every
parent a `Stack-Base` merge on its first-parent line brought in, each at the newest head
merged —
a parent a later assembly dropped because it landed included, since its merge is still
history. Whether a branch is one is its name alone — a `stack-base` segment followed by a
plan and a node, `<host prefix>stack-base/<plan>/<node>` — never its commits nor this
host's record of an assembly, so a host that never saw it assembled reports it the same,
and a branch cut from a stack base, or standing at its very head, is never reported as one.
`next` then names no landing verb, because a stack base is drafted against and never landed, and the human rendering prints a `stack base:` line.
Omitted for every other branch. The same version moved what `branch.base` means: it was
always the identity's root, and is now the base the branch is judged against — the one
the session that cut it recorded, as its publication resolves it now, and the root only
where no session recorded one — which is also the base `recoverable` lists the branch
against. A change drafted on a stack base is measured by its own commits rather than by
its parents' merges, and one standing at the stack base's head has nothing to publish.
Version 13 is `publication.draft` reading `{"kind": "kept-for-review", "checks": …}`: a
draft held for a person's review under `change-open` with approvals required, described
as "required checks are green; held for a person's review". `draft-kept-for-review` is
folded with `change-drafted` and `draft-lifted` — by line order within a stream, by stamp
across streams — so a later lift ends it and a later `change-drafted` replaces it.
`checks` is what the latest publication knew: `passed` or `passed-with-skipped` from its
watch (the event now carries the verdict; a record without it was only ever written
green, so reads as `passed`), or `unchecked`, from the `change-drafted` of kind
`kept-for-review` a `--defer-checks` republication records. A watched republication
records `awaiting-checks` and then its own keep. Every earlier kind and key is unchanged,
no host-state schema version moved, and an older build sharing the state root notes a
`kept-for-review` record it has no word for as a gap rather than misreading it.
Two rules follow, and they are the ones the goldens exist to enforce:

- **Every change to what the object carries bumps the version**, in the same change
  that re-makes the goldens. A field added, removed, renamed, or retyped without
  that is a consumer reading a shape it was told it would not get.
- **A field that holds nothing is omitted rather than written as `null`.** A
  consumer that has never heard of a field must not be handed one, and `null` and
  absent are different answers to "was there a session".
- **A version this build does not read is refused where the object is read**, by
  the conversion that decides it — so a document declaring one does not deserialize
  at all rather than becoming a value a reader has to remember to question. The
  number exists to be acted on, and reading a v2 document as a v1 one is reading
  fields that moved. A key nobody declared is refused for the reason the registry
  document refuses one: it is usually a typo for one that matters.

`crates/onevcs/tests/golden/status-report-v13.json` and
`status-report-v13-minimal.json` are those bytes — a report carrying every optional
field it can carry at once, and one carrying none of them — compared byte for byte
against the real CLI's own output by
`the_status_report_is_the_versioned_object_its_goldens_record` in
`tests/e2e/accounting.rs`, and read back *as reports* by `status::round_trip` — the
same two files, held from both sides, so the bytes a consumer meets and the shape it
parses them into cannot drift apart. That is also why a golden's stand-in for a
session token is a token (`s-000000000000`) rather than a placeholder shaped like
one: a golden nothing can parse is the opposite of what a golden is for. Three fields cannot share a golden with the rest and are
covered by name elsewhere: `next.command`, which no report carrying an open change
request has (there is nothing to advance), `notes`, which reports a gap in what
could be *read* rather than anything about the work, and `retired`, which only a
branch nothing holds carries — the opposite of the golden's branch, held in a checkout
and a run clone with an open change request — and which `tests/e2e/retire.rs` holds
by name.

**Recorded contract conflict: the approved draft amendment says "`just work-status`
renders it", and this repository has no such recipe and cannot have one.** The
approved surface for the draft reason ends *"…and `just work-status` renders it"*.
The clause is reproduced here rather than dropped, because a clause nobody can
satisfy is still the contract until somebody amends it — but it names a command that
does not exist in this repository, and the reason is structural rather than an
oversight anybody can fix by adding a recipe. `just --list` here is the *development*
command surface for building and verifying `onevcs` itself — `check`, `gate`, `test`,
`lint`, `doc`, `msrv`, `semver-check`, `run` — and it holds no verb that reports on a
piece of *work*, because work is what the built artifact is asked about rather than
what the build is. The operator surface for that question is `onevcs status REF`, and
`just run status REF --json` is what driving it through `just` spells.

So the **capability** the clause asks for is implemented — the record reader gains
the reason and the report renders it — and only the *name* is unsatisfiable. Nothing
here has been renamed to close the gap: adding a `work-status` recipe that shells out
to `onevcs status` would make this document true and the justfile wrong, putting one
repository's operator vocabulary into another's build file. Amending the clause to
name `onevcs status` is the fix, and it belongs to whoever owns the amendment.

| Item | Inferred shape | Why |
| --- | --- | --- |
| `status REF` | one operand, four spellings, read in the documented order | A change request's URL, a session token, a branch name, and a commit are four names for one piece of work, and which one somebody has depends on where they are standing. Four options would make a caller say which they hold; one operand does not. First match wins, so a session token is a session token even where a branch of that name exists, and ambiguity is *within* a spelling — one branch name in two identities — which is refused naming every candidate. |
| the sections | identity, session, branch, publication, checks, merge path, next | What an agent had to reach outside for, in one place. `next` is the surface the branch-keyed refusals already are: a report that diagnoses without naming the command that advances the work leaves an agent to invent one. |
| `landed` | decided from the base's own history, in four tiers, naming the one that decided it | Publication squashes, so a branch that landed is an ancestor of nothing afterwards — and the content comparison that used to answer this is an inference that stops being true the moment anything else lands on the base. The tiers are recorded below. It is the same question `vcs::collect` excludes a branch on, which is what keeps the report and `recoverable` from disagreeing about one branch. |
| `publication.draft` | the `DraftReason` currently holding the change back, omitted where nothing is | The one thing a draft change request cannot tell anybody. The approved amendment puts the reason in the publication record — the session's own event stream — and **nothing in the change request's body**, so a host renders that the change *is* a draft and never why. This report is where that record is read back, because it is the only place in this crate that reads a stream for a person. The reason is `DraftReason` itself rather than a second shape beside it, `kind` and all: a consumer that routes on `awaiting`/`target`/`reference` to decide when to lift is reading the same fields the publication was given, and one that reads `held` knows the session holding it is what lifts it. Omitted for a change nobody drafted **and** for one whose draft has been lifted, which are one answer — nothing is holding this back now — and the history of both is in `onevcs events`. Since version 13 it may also be `{"kind": "kept-for-review", "checks": …}`, a draft policy holds for a person's review, whose `KeptForReview` and `ReviewChecks` types sit beside `AwaitingChecks` in a private module. |
| `publication.held_as_draft` | what the host says, omitted where it could not be asked or would not say | The record above says why a draft was opened; the host says whether one stands, and the two are two facts — a draft lifted on the host by hand is one the record still holds a reason for. Never `false` for a host that would not say: "not a draft" is what lets a change be asked to merge. |
| `publication.described` | the newest `change-described`, omitted where there is none | `change describe` is the one write to a change request's prose after it exists, and the stream is the only record of it. The report names when, the artifact the body is readable under, and the title where the description replaced it — never the body itself, which is prose of unbounded size and is what `onevcs artifact cat` is for. |
| how a lift is read | the newest `change-drafted` held against the newest `draft-lifted`, across every stream of the branch | A publication carrying no reason is what lifts a draft, and a branch-keyed verb writes its own stream — so the draft and the lift routinely sit in two *different* records of one branch, and a reader that consulted only the drafting stream would report a reason nothing is holding. An equal stamp clears the draft: the two cannot be simultaneous, so it is a clock that could not tell them apart, and reporting a spent reason sends somebody to wait for a release that has arrived. |
| the host section | degrades, never fails | `status` reaches the host for what a change request is doing now, and everything else it reports is answerable offline. A command that failed because a network call did would leave an operator with none of the answer. |
| `--json` | the same object, on stdout | The scope note `recoverable` carries does not apply: `status` is asked about one piece of work by name, so there is no unstated scope for a reader to mistake. |
| `import BRANCH --repo PATH` | the operands `recover` already takes | It is addressed at one branch of one identity, so it is reached the same way the two branch-keyed verbs are. Where it looks with no `--from` is `branch::locate` — the same search those verbs use, run clones included. |
| `--from SOURCE` | a repository path, or a remote ref | The two places a branch that is not already reachable can be. Decided by what the value *is* — a directory is a repository, anything else is a remote of the destination — rather than by trying each until one works, because a fetch that fell through to the wrong one would import somebody else's commit under this name. |
| `--as NAME` | an alternate local name | The `preserved/<name>` move, which exists because a session's branch pin is refused unless the base carries what the name means: work whose name is spent needs a second name before anything can take the first. |
| ref writes only | no checkout, no working tree | It fetches into a scratch ref, judges there, and points the destination's ref at it. A name the destination has checked out is refused rather than written: moving that ref leaves git holding a tree that describes a commit the branch no longer names. |
| the non-fast-forward refusal | names the commits that would be lost | A branch in a registered checkout is the durable record of whatever wrote it, and this verb is reached by somebody who wants a *second* copy reachable. `--as` is the way through, and it is only the right way through once an operator can see what the name they asked for already holds. |

## Whether work landed is decided from history, and the answer says what decided it

**A report that infers is a report that is sometimes wrong, and this one's wrong
answer is dangerous.** Whether a branch's work had reached its base was
`git diff --quiet <base> <branch>` over the whole tree, reported as a fact. It is an
inference and it is wrong as soon as anything else touches the base, related or not:
a branch that had landed read as work nobody published, and `recoverable` printed
`Resume: onevcs publish-branch <branch> --repo …` under it. That line is an
instruction, and following it on a landed branch re-opens a change request for work
`main` already carries. One report listed eighty-five preserved branches with three
just-merged ones at the top, each carrying it.

So landing is decided from history, in four tiers, most certain first, and the answer
names the tier that decided it. `landed.rs` is the one place they are asked, so
`status` and `recoverable` cannot come to disagree about one branch.

The tier that matters most is not the one that reads a change request. A
`local-direct` landing opens none, so tiers 1 and 2 have nothing to read and the whole
answer rests on what this crate wrote onto the base and on what the comparison of
content can still see there — which is exactly the case an operator met, one command
away from re-publishing work `main` already carried.

| Item | Inferred shape | Why |
| --- | --- | --- |
| tier 1 | a recorded landing: a landing commit recorded for the branch, which the base carries | Exact, permanent, and immune to whatever is edited afterwards. What writes one today is a merge this host *performed* — the `change-merged` and `merge-completed` events carry the commit — so a merge this host only waited for records nothing yet, and the field is defined so that the node which watches one land has somewhere to put it. The three tiers below are what answer until then. |
| tier 2 | the change request's number, in a commit the base's history carries, bounded by the fork point | The host writes it into the squash commit it lands, so it answers for anything merged through the host by anybody, with no write of ours and however far the base has moved since. Three spellings are matched — the number in a subject, a merge commit's sentence, and the URL itself — each with its own punctuation around it, so `#1` cannot answer for `#12`. |
| tier 3 | `<prefix>Landed-Commit:` on the base, naming a branch commit | The one landing that opens no change request is `local-direct`, and nothing else would ever say so. It names a commit rather than a branch name because a name is spent and re-cut. |
| tier 4 | the content comparison, over the paths the branch touched, and never a `yes` | Last, and labelled as the inference it is. Scoped to the paths the branch touched rather than the whole tree, so unrelated work landing beside it does not change the answer. The base carrying what the branch changed is `unknown` — consistent with a landing nobody recorded, and with somebody else making the same change. **Kept, and deliberately.** Removing it was the second of two fixes proposed for the defect `in-part` closes, and it is the wrong one: its `no` is the only answer available for a branch with no session record, no change request and no trailer — one cut by hand, or one whose records a host has lost — and there are dozens of those on a working host. Without the tier every one of them reads `may have landed`, which is the answer that hides preserved work. The first fix trades nothing; the second trades a wrong `no` about landed work for a wrong `unknown` about unlanded work, and the second is worse. |
| the last thing history says | the base's history already took a change under the subject a landing of this branch *would* have carried → `unknown` rather than `no` | Not evidence for a landing and never a `yes`: subjects are prose. It is evidence that the answer is not knowable, and it is what stands between a `local-direct` landing nothing recorded — no change request for any tier to read — and a row telling an operator to publish work the base already has once those paths are edited again. The subject compared is the one a publication of this branch would land under, because that is what a squash of it writes; every subject searched for would match the change below it in a stack as readily as its own. |
| the guard on tiers 1–3 | the landing commit is asked whether it carries everything the branch changed since it forked; a branch holding anything it did not is `in-part`, answered by the tier that found the landing | A landing lands what the branch carried *then*, and a session continuing a name that already means something commits onto the same branch — a row that read that as finished would hide unpublished work, the one direction this must never fail in. Asked of the *landing* commit rather than of the base as it stands now, which is what keeps the guard from being the inference the tiers replace: the base moves, and the commit that landed the work does not. What the guard decides is *which* of a tier's two answers it gives, and no longer whether that tier answers at all: declining used to drop the finding and fall through, so the strongest evidence there is — a merged change request whose URL the same report prints two lines above — was discarded for a comparison that cannot survive a squash merge, and a retried branch is the ordinary case. A lower tier is still asked first, because a branch that landed twice has a second landing that does account for all of it; the kept finding answers only once none has. |
| `Landed` | `yes` (carrying its evidence) / `in-part` (its evidence and `unlanded`) / `no` / `unknown` | Four answers because each is real. The third and fourth: a branch that landed with no change request and not through this crate leaves nothing in history to read, and reporting that as `no` is what puts a resume instruction under work that is already on the base. `in-part` is the state the code had no word for — *a known landing with unlanded commits above it* — and it is what a retried dispatch leaves behind, which on a host that retries is the normal branch. The evidence travels *inside* both answers a record decided, so a landing with nothing behind it is unrepresentable. |
| `in-part`, on each of the two questions asked of a landing | **not** a landing for "is there work left to publish"; **is** a landing for "what commit did this work reach the base at" | The two readers want opposite halves of one answer, which is why one alternative carries both rather than two answers sitting beside each other. `is_landed()` is the first question and answers `false`, so `recoverable` keeps the row and its `recover_command`, `Landing` is not `landed`, and nothing tells an operator the work is finished. `release status`, `release acknowledge` and the release correlation on a session's stream ask the second and take `evidence.commit()`, because the part that landed reached the base at exactly that commit — which is what lets a hold on a release that has already happened clear instead of waiting for ever. |
| `unlanded` | how many commits the branch holds that the landing does not integrate, as a `NonZeroUsize` | The count is what makes the answer readable as an amount of work: one commit above a landing is a follow-up, thirty is a branch whose landing says almost nothing about it. Counted by walking the branch newest-first and stopping at the first commit the landing already integrates — a squash lands a prefix, so what is left over is a suffix — which costs one question per commit it counts rather than one per commit the branch has. The tip is counted rather than asked about, because the guard has just been told the landing does not integrate it, which is what makes the count non-zero *by construction* rather than by a check. Zero is not a value it can hold: a landing with nothing above it is `yes`, and a document claiming an in-part landing of nothing is refused where it is read. |
| `LandingEvidence` | `recorded-landing` / `change-request` / `trailer`, each with the commit | Naming the tier is half the answer: "it landed" is exactly the claim that used to be an inference, and a reader has to be able to tell a record from a comparison. |
| `publication.state` | the seven it had, plus `maybe-landed` and `landed-in-part` | The eighth is the answer version 1 had no room for and reported as `landed`; the ninth is version 5's, and it is `Landed::InPart`'s word. Every one of these is **derived** from `landed` rather than written beside it, which is what stops the two from disagreeing — a report saying `landed-in-part` beside an answer that is not `in-part` is refused where a report is read. The human rendering's `landed:` line is the word it always was (`in part`, here) with the tier that decided it, and the count the landing does not carry, on the line below. |
| `Recoverable.landed` | the same value, on every row | The row is read to be pasted. A row whose work *landed* carries an **empty** `recover_command` rather than a command with a warning beside it, and no `Resume:` line in either rendering. A row nothing can decide about keeps the argv — it may be work nobody published — and loses only the label that reads as an instruction. A row that landed **in part** keeps both the argv and the `Resume:` label, because the commits above the landing are work nobody published; what it gains is the landing named beside them, so an operator publishing the rest can see what the base already carries. |
| `Vcs::preserved(scope)` | `recoverable` plus the rows it withholds, and required rather than defaulted | `recoverable` answers "what is left to publish" and must never hand a caller a branch whose work is on the base. But an exclusion nobody can see is how preserved work goes missing, so those rows are reachable — through the seam, so a supplied implementation answers this command too. No default body: it could only answer the *narrower* question under this one's name, and an implementation whose wider answer really is the same one has only to say so, as `onevcs-testing` does. |
| `recoverable --all` | the flag that reaches it | Off by default: the report is read to decide what to publish, and a branch whose work is on the base is the one row whose command must not be pasted. Only *those* are withheld — a branch nothing can decide about may be work nobody published, and withholding it is how preserved work goes missing, so it is listed saying so. Every rendering, `--json` included, names the flag whether or not anything was withheld: what a report leaves out is exactly what nobody can see it left out. |
| `recoverable --repo` | optional; the identity a registered alias, a registered checkout's path, an identity key, or an origin names, resolved by the one resolution `publish-branch --repo` makes | Scoping by working directory meant an operator had to `cd` into a checkout to ask about it, and a wrapper run from another checkout could not ask at all. The same resolution rather than a second one, so the two verbs cannot disagree about what a value names. That resolution is also what "a path inside a registered checkout" means here: a registered checkout's own path, in any spelling that canonicalizes to it — a directory below the checkout names no repository, and both verbs refuse it naming the value. Accepting one would change the resolution every `--repo` verb shares, which is not this flag's to do. With it, the scope is that identity wherever the command runs, and the scope line says `--repo` decided it rather than claiming the command ran in the checkout; `--json` keeps that line on stderr and the document unchanged. A value naming nothing is refused naming the value, and lists nothing — widening to every identity would answer a question nobody asked. Without it, both directory-decided views are exactly what they were. It composes with `--all`, whose meaning does not change. |
| `recoverable --session` / `--label` | optional and repeatable; the branches the named sessions hold or held, and the branches of the sessions carrying every label pair given — combinable with each other and with `--repo` | The join a consumer used to make by hand: which of these preserved branches are *this run's*. It is one filter with one meaning — a row is answered with when some session record of this host naming its branch was selected — so a branch a retried session continued is still that session's, which is what "hold or held" means and what filtering on the row's own `session` field could not have said. A token no record names is refused **by name**: "nothing of that session is left to publish" and "there is no such session" are different answers, and a consumer holding its work behind the first must never be handed it in place of the second. A label pair nothing carries is the first of those and answers an empty report with status `0`. Both narrow the *scan* rather than the output — an identity none of the selected sessions belongs to is never opened, a checkout none of them can hold a branch in is never opened, and a name none of them holds is never counted — which is the whole point: a hook asking this question at the end of every turn cannot afford a read that walks the host to answer about three branches. Every rendering names the narrowing, for the reason `--repo` and the withheld note are named: an answer narrowed to one run's sessions reads exactly like an empty host. |
| `Recoverable.session` / `.labels` | the token of the newest session record naming the row's branch — `null` for a branch no record names — and that session's labels, `{}` where there are none | Written on every row, `null` included, so a reader routing on them meets the key everywhere. The newest record is the end of the branch's chain of retries, an open one preferred, which is the preference `onevcs status` already makes when it picks whose evidence a branch's is — so the two cannot come to name different sessions for one branch. A `worktree-agent-*` orphan is what `null` is for: work left behind by something this crate never opened a session for. |
| `Vcs::recoverable_matching` / `preserved_matching` | defaulted, and the default is the meaning | The narrowing is a property of the host's session records, which every implementation shares, so the default body decides it and no implementor has to. What an override buys is not a different answer but a cheaper one — an implementation that knows where it looks can decline to look — which is what `Git` does with it. Defaulted rather than required for the reason `preserved` is required and not defaulted, read the other way: there is one right answer here and it can be written once, where there were two questions there and only the implementation knew the second. |

```
onevcs recoverable [--repo <PATH>] [--all] [--label <KEY=VALUE>] [--session <TOKEN>] [--detail <full|decision>] [--json]
```

## One more: the disk this tool fills, and the verb that empties it

The same gap again, one layer down. Every branch-keyed landing cuts a run root
under the state root — `workspaces/publications/<slug>-<unique>` for
`publish-branch` and `workspaces/recoveries/<slug>-<unique>` for `recover`, each
holding a clone, a worktree, and the merge path's preserved logs — and **nothing has
ever removed one**. Measured on the host that motivated this: thirty-one
directories, forty-nine gigabytes, none of them ever reaped, because no verb this
tool has knew the directory existed. A full disk took that host down twice during
one three-day run and stopped the operator issuing any command at all.

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] the half of this
surface the repository can reach is gated: `sweep::DEFAULT_MIN_AGE_HOURS` is the crate's
one source for the default, `cli.rs` takes the parser's from it, and the contract suite
holds it to the sentence below. The other half is a value in a repository this one does
not depend on and cannot build, so a check here would either vendor a copy of it — the
second source the rule exists to prevent — or reach the network from an offline gate.
Recording the shared surface is what lets the composing caller reconcile it, and is why
neither side may amend it alone. -->

```
onevcs sweep [--dry-run] [--min-age-hours HOURS] [--format text|json]
```

The flag surface is **shared with `oneagentgraph sweep`**, spelling for spelling
and default for default, because one composing caller (`ai-orchestrator`'s
`just sweep-scratch`) forwards its own arguments to both unchanged. Neither side
may depart from it alone. That is why the report's machine-readable form is
`--format json` rather than this crate's usual `--json`: the other verb spells it
that way, and the two are forwarded to as one. The JSON shape, and the rule that
every family the report names is examined or owned, are an approved amendment in
`docs/contract.md`.

**Why the verb is here rather than in a general-purpose sweeper.** What makes a
publication workspace reclaimable is `onevcs` state: its merge path has recorded a
verdict under it, and no live session holds its occupancy lease. Both are facts
this crate can read, and neither is one a caller should be asked to supply — a
caller-supplied liveness proof that is wrong deletes a publication worktree
somebody is still gating, and it is a seam no other crate could honestly test.
`lock::try_exclusive` over `workspace::occupancy_identity` answers the second, and
it is the same evidence `recoverable` uses to decide a branch is not being written
to; `branch::prepare` takes that lease for the whole of a landing so there is
something to read.

| Item | Inferred shape | Why |
| --- | --- | --- |
| `sweep` with no operand | the two families this crate cuts run roots under, and the session records beside them — nothing else | It is asked about this tool's own disk, and a path operand would make it a general-purpose remover pointed at whatever a caller typed. `branch::Verb::ALL` is the list, so the verbs that make the directories and the verb that reaps them cannot come to disagree about where they are. |
| `--dry-run` | reports the same decisions and removes nothing | What a caller wants from a rehearsal is what the real run would decide, so the two runs differ in the removal alone. |
| `--min-age-hours HOURS` | a window, defaulting to 24 hours | Parsed into a `Duration` at the boundary, so nothing past the parser can be handed hours that are negative, infinite, or not a number. |
| `--format text\|json` | `text` unless asked; `json` is one object, from the same value the text form renders | A consumer host was parsing the prose with `awk` to count what the sweep examined and to compose the list of families it left alone and who owns each — and both verbs it composed answered that in no form a script could read. One value rendered two ways is what keeps the JSON and the prose from ever disagreeing. |
| the exit code | `0` whenever the sweep *ran* | A run root it could not prove dead, or could not remove, is a line in the report. A caller that got a non-zero code for a directory somebody else is inside could not tell that from a sweep that never happened. |
| the report | every family examined, every family it did not examine with why and **who reaches it**, what it reclaimed, every retained directory with its reason, and every session record it considered with what became of it | It is read to decide whether the disk is accounted for, and a directory that vanished from it reads as one nobody had to think about. A record silently removed is the same defect one verb along: it is a session an operator can no longer close, publish, or adopt. A family named with nobody to reach it is the same defect again: the consumer host composed the owners itself, from prose. |

**The session records are litter of the same kind, and this is the one verb that
removes one.** A record whose owner process has gone, whose run root nobody is
working in, and whose session left nothing behind — no commit on its branch that no
`origin` ref carries, in the run clone or in the execution checkout `workspace::close`
hands it back to, and no uncommitted tree in its worktree — is a file nothing will
ever read again, and nothing had ever removed one: seven of them above a launch made
a real refusal arrive in the same shape as seven ignorable ones.

| Item | Inferred shape | Why |
| --- | --- | --- |
| where a record is reaped | `onevcs sweep`, never `onevcs session holders` | The enumeration is an interlock a consumer runs on every launch, so a read that deleted made that caller the one performing the deletion. It deleted the record of a node that had settled `failed` with its branch preserved, which took that clone off the list `workspace::checkouts_of` hands every verb that searches a branch by name: the continuation onto that branch then found nothing carrying it, cut a fresh one under the same name, and the publication refused for having no commit that describes a change. |
| what makes a record spent | nobody answering for it *and* nothing behind it, asked in that order | The owner process is two file reads, the run root's occupants walk every process on the host, and the work question runs `git` — so the cheapest answer that retains runs on every record and the dearest runs only on the ones the others have given up on. The third is the one the first two cannot ask: both ask whether anybody is *answering* for a session, neither asks whether it left anything behind. |
| a spent record inside the age floor | kept, with the floor as its reason | The same promise the directories get, for the same reason: `onevcs session open` prints a token and exits, so a record written a minute ago belongs to a session whose dispatch has not started working yet. |
| a record this host would not remove | kept, and named in the report with the reason | The one caller has a report to say it in, so a warning beside it would be the same fact in two shapes. |

**Retain rather than remove whenever the answer is not proven.**
The state root is shared by several managers on one host. A run root whose owner
cannot be proven — one holding no run clone this crate would have cut — is
retained and reported; a run root a live session holds is retained, reported, and
nothing inside it is signalled. During the incident, 41 GB in a sibling
orchestrator's root had to be left untouched for exactly that reason, and a sweep
that guessed would have destroyed another manager's live work.

**The rule is enforced where the run roots are made, not only where they are asked
about.** `branch::prepare` runs the same judgement over its own family before it
cuts the next run root, so the two verbs that fill the disk are the two that empty
it. A verb nobody remembers to run is how thirty-one workspaces accumulated in the
first place, and this is `workspace::reclaim`'s shape — the lifecycle clones have
been reclaimed at `session open` since they existed. A pass that could not run is a
warning on stderr and never a refused landing: what it reclaims is the *previous*
runs' leftovers, and a publication lost to those is the failure the whole rule
exists to prevent.

**And a landing releases its own build output as it ends.** Enforcing the rule at the
next landing still kept every finished workspace for a day: two publications in quick
succession left about 15 GB and 20 GB, a host reached 378 MB free, and writes failed
until somebody ran a sweep with no floor. So `branch::prepare` hands its landing a
value whose drop is `sweep::release`, which runs however the landing ends, while the
branch's publication lease is still held.

| Item | Inferred shape | Why |
| --- | --- | --- |
| what a release removes | everything under the run root but the preserved logs, and the `released` mark it writes first | The clone, the worktree and each scratch tree a push was made from are build output. The logs are what every `push` event and every refusal names by a path under the run root, so moving them would leave those paths dangling; they stay, and the mark is what lets the sweep own a run root with no clone left in it and reap it past the floor. A record that has to outlive the build output belongs in `KEPT_ON_RELEASE`. |
| which proofs it asks | the sweep's own, less the two that stand in for the landing having ended | Nobody else holds the occupancy lease, emptying it is this host's to do, the clone holds no work `unpublished_work` names, and nothing inside would not stop. A recorded verdict and the age floor are the sweep's ways of knowing a landing ended, which the landing knows first-hand — and the floor's purpose, keeping the evidence, is met by keeping the logs. |
| work the clone holds | kept unless the checkout the branch was read out of reaches its tip | The same `refs_reach` test a returned slot and a closing session are held to. A refused landing hands its branch back to that checkout, so its workspace holds nothing that is not preserved somewhere else; a commit made only inside the workspace is not, and keeps it. |
| a workspace kept | whole, with the reason on stderr in the words the sweep would retain it with, and never a failure of the landing | Whatever the publication answered has already happened. The sweep reaps it later by the rule above. |
| when it runs | before the publication lease is released | The lease is the landing's last field and the release is the drop before it, so no inventory read finds the branch unheld while its workspace is being torn down. |

| Item | Inferred shape | Why |
| --- | --- | --- |
| how long the evidence lasts | the age floor: 24 hours by default, from the last write anywhere under the run root | The preserved merge-path logs are what an operator reads *after* a publication failed, and they live under the run root — which outlives the worktree the publication was built in — so reclamation is the only thing that takes them. Both ways of asking answer to the same floor, so the evidence a landing left cannot be taken by the landing after it. |
| a clone holding work no origin has | kept past the floor, bounded to the most recently written of its family | `sweep::RETAINED_UNPUBLISHED` *is* `workspace::RETAINED_DEAD_RUNS` rather than a second number equal to it: one bound on one question, asked of the lifecycle clones there and of the landings' workspaces here — and stated nowhere as a literal, because a number repeated in prose is the drift this record exists to prevent. The newest are what it keeps, because the failure somebody reaches for is the one that just happened, and keeping every one forever turns a scratch root into an archive nobody prunes. |
| what "no origin has" means | commits no `origin` ref carries **and** nothing decides that its work reached the base | `vcs::collect`'s own two questions, so the report that offers work for recovery and the rule that keeps its workspace cannot disagree. Publication squashes: ancestry alone would call every finished workspace unpublished work. The second question is `landed::decide`'s and is asked through it, which is the correction: it used to be a bare comparison of trees, which is that module's *last* tier and the one it says must never answer `yes` — so a workspace whose clone had not fetched since before its branch landed was kept for ever on a comparison against a base predating the evidence, while the listing beside it dropped the branch as landed. A workspace whose branch is decided landed is reclaimable; one decided landed **in part** is retained, because the commits above the landing are work nobody published; `no` and undecidable retain, the second most of all, since a workspace that may hold the only copy of somebody's work must never go on an answer nothing could decide. |
| the processes a reclaimed workspace left running | stopped, `SIGTERM` then `SIGKILL`, before anything is unlinked | A publication runs the repository's own verification and verifications start daemons. Two Nx daemons outlived their publications by 33 and 16 minutes during the incident, pinning roughly 14G, and unlinking files a live process holds open frees none of their blocks — so a removal that left them running would report a figure the disk never gets back. |
| which processes those are | the ones whose **working directory** is inside the run root | It is what a hook's children inherit and what nothing else on a shared host has. A name or a command line would be this crate guessing which of a host's processes are its business. This process, everything it descends from, and any pid at or below `1` are never signalled — an operator who ran a sweep from inside a workspace is not a daemon. |
| a workspace whose holders would not stop | kept, reported, and not removed | Half-emptying a tree a live process is still writing into is worse than the tree that was there, and the space would not come back anyway. |

**Three boundaries are deliberately outside it, and each is owned.**
`workspaces/<identity>/runs` is the per-run lifecycle clone root, which
`workspace::reclaim` keeps as a bounded recovery history so a dead run's branch stays
reachable; `workspaces/<identity>/pool` is the warm slots `pool::place` hands the next
session; and the unpublished branches sessions left behind — in the identity's
registered checkout after a hand-back, or still only in a run clone — are what hold a
run root from reclamation at all. This verb reports each as a family it does not reach
into, with the verb that does (`onevcs recoverable`, `onevcs pool status` and `pool
prune`, the identity's next `session open`), rather than reaping any of them — and
forgetting a record is not reaching into one, because what a spent record names is a
run root whose session left nothing behind, which is one `workspace::reclaim` removes
on sight. **`recoveries` is inside**,
and that was a decision rather than an oversight: it is the same directory shape
cut by the same function under the same two proofs, and leaving it out would mean
one of two families filling a disk that the other no longer does.

The age floor's default is `24` hours, and that number is the half of the shared
surface a caller never types — so it is the half that can drift without anybody
noticing. `the_sweep_age_floor_defaults_to_the_number_the_record_states` in
`tests/contract.rs` reads it back out of this sentence and holds clap's own default
to it, which means moving the number here or in the parser alone fails the gate.
What this repository cannot check is the *other* side of the shared surface: that
`oneagentgraph sweep` still spells the same option and answers to the same default.
That reconciliation belongs to the caller that composes the two, and is why neither
side may amend the surface alone.

The verb adds no public library item: `sweep` is a private module, and what the
CLI gains is the verb and its three options.
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] the shared-surface
record ends here. -->

## The releases a repository publishes, and the six verbs that ask about them

The release surface is three **approved amendments** in `docs/contract.md`. The first
is the host's half — the types, the host document, the baseline, the
acknowledgement, and the three event kinds — held to the code by
`the_amendment_declares_the_release_surface_it_added` in `tests/contract.rs`. The
second is the producer's half: the canonical `release-targets.toml` a repository
carries at its own root, its schema in full, and the three library calls over it,
held to the code by `the_amendment_declares_the_producer_declaration_it_added` and
`the_canonical_declaration_the_amendment_spells_is_one_this_build_reads`. The third is
the consumer's half — the three layers a repository's targets come from, their fixed
order, and the discovery call over them — held to the code by
`the_amendment_declares_the_three_layers_a_repositorys_targets_come_from`. What is
recorded here is the command surface, which the approved usage block does not
spell, and the handful of shapes the three amendments left to inference.

```
onevcs release targets REPO [--json]
onevcs release discover REPO [--json]
onevcs release latest REPO [--target NAME] [--json]
onevcs release status REF [--target NAME] [--json]
onevcs release acknowledge REF --target NAME --version VERSION [--supersede] [--json]
onevcs release declaration PATH [--json]
```

`REPO` is the identity key, registered alias, origin URL, or path every other
command takes; `REF` is the four-spelling reference `onevcs status` takes; `PATH` is
a repository's root or the declaration in it, and the row below says why that one is
not an identity. The block is read beside the contract's own by `tests/contract.rs`
and `tests/e2e/support.rs`, exactly as the four verbs above it are.

| Item | Inferred shape | Why |
| --- | --- | --- |
| the release-targets document's location | `$ONEVCS_HOME/releases.yml`, with **no** registry key and **no** version bump | See the argument below, which is the whole of why there is no `releases` key to find. |
| the release record's path | `$ONEVCS_HOME/releases/<identity>.json`, with `/` flattened to `-` and a digest where the identity cannot spell a filename | The amendment names the path with the identity in it, and an identity key is not a filename. The document carries the identity it is about, and a read that finds another one's refuses — so two identities that flatten to one name are caught rather than answered about wrongly. |
| `observed` in that record | `{target: {landing_commit: version}}` | The amendment says `release-observed` fires **the first time** a landing is released, and "the first time" is not decidable without remembering. It is the smallest thing that decides it, and nothing reads it but that decision. |
| `AwaitingHumanStep.since` | the landing commit's own committer date, read from the copy that answered the landing question | A wait has to be measured from something, and the landing is the only event a human-step target has. The committer date rather than the author date, because a squash lands a commit authored days earlier. Where no repository this host holds can read the commit, the answer is "not answered" naming that — never a wait measured from a moment nobody knows. |
| a landing with **no** baseline record at all | the same answer an `unestablished` one gets | A target added to the document after a change landed, and a landing whose probe failed, leave this crate in one state: it does not know what was released then. Comparing against a probe now would be unsound for the same reason in both, and the same later `NoRelease` answer repairs both. |
| the actor | `ONEVCS_ACTOR`, otherwise `USER` or `LOGNAME`, otherwise `unknown` | `acknowledge_release` takes no `Providers` and so has no `RemoteHost` to ask who is authenticated. The environment is what is left, and a host that says nothing records `unknown` rather than having somebody invented for it. |
| `TargetName` | non-empty, at most 64 characters, starting with a letter or a digit, then letters, digits, `-`, `_`, and `.` | It names a key in the persisted record, a file-safe token, and a `--target` operand, so what may spell one is decided in the conversion rather than by whichever of the three met it first. |
| a script probe's path | relative, and with no component that leaves the repository root | The form exists to run what the repository being released **carries**, so a path that leaves it is refused where the document is read rather than resolved at the moment it would be executed. |
| a probe's environment | `PATH`, `HOME`, and — where this host has them — `SYSTEMROOT` and `USERPROFILE` | The amendment says "an explicitly constructed environment"; these four are what a probe needs to be found and to read its own configuration. Everything else the caller was holding, a credential for something unrelated among it, is not a probe's business. |
| `release declaration`'s operand | a path — a repository's root, or the `release-targets.toml` in it | Every other verb takes the four-spelling identity, and this one deliberately does not: it reads a file a *checkout* carries, and the case a consumer asks about is a repository this host has never registered. A directory or the document itself, because a caller with a checkout and a caller with a file both have to be able to spell what they have. |
| the readable schema-version range | `OLDEST_SCHEMA_VERSION = 1` up to `SCHEMA_VERSION = 3`, then lenient above it | The amendment names the version a producer writes; what it leaves to inference is that the *floor* is a second number rather than the same one. They are two promises — a producer writes the newest, a consumer reads from the oldest up — and collapsing them into one constant is what would refuse the six committed declarations that are still at version 1. Version 2 moved which identifiers are expressible and no key; version 3 is the first that adds one, so which keys a `[[target]]` has is asked of the version the *document* declared, and an unrecognized key is still refused *by name* quoting that version. |
| a version 1 declaration naming an npm scoped package | read, not refused | The rules file refuses a `version: 1` file that names `trailer_prefix`, and this deliberately does not follow it: there the key changes where provenance is written, so the two readings diverge; here the identifier means the same artifact at either version, and the files that name one are already committed in repositories this crate does not own. The version says what a producer *states* about their document, not a second gate the identifiers are put through. |
| `RegistryId`'s registry half | one word of lowercase letters, digits and `-`, open rather than a closed set | `crate`, `pypi` and `npm` are what this repository's probe answers for, and six repositories write these declarations. A closed set at this boundary would refuse an artifact somebody genuinely publishes — a container image, a registry nobody has needed yet — with no way to grant an exception, so what is closed is the shape. |
| `RegistryId`'s name half | either a plain name — a letter or a digit, then letters, digits, `-`, `_`, `.`, `@`, `/` — or the npm scoped form `@scope/name`, whose scope and package are each a letter or a digit then letters, digits, `-`, `_`, `.`; at most 128 characters with the registry | The name becomes a path segment of a registry URL wherever one is asked, so it is held to the alphabet crates.io, PyPI and npm all serve rather than to whichever of them a reader asks first. The scoped form is spelled out rather than left to the alphabet because a name it can hold is a name it must mean: `id` is *exactly what that registry serves*, and npm serves `@oneharness/cli-linux-x64`. A grammar that only allowed `@` and `/` as characters still refused every scoped name as a class, since one cannot open with a letter or a digit — which made a producer choose between declaring artifacts npm does not publish and hiding ones it does. A leading `@` therefore commits a name to that form and is decided in full there, so `@`, `@/cli`, `@scope/` and `@scope/a/b` stay refused rather than being read as a plain name that happens to start with an `@`. |
| a declaration with no `[[target]]` | refused | "This repository publishes nothing" and "nobody has said what this repository publishes" are different answers and a consumer holds on one and acts on the other, so a document that declares nothing says *less* than no document at all. `scripts/release-probe.sh` already refuses the same state in this repository's own declaration. |
| a declaration's prose fields | non-blank, no control characters, at most 400 characters | `what`, `published_by` and `why` are operator-written text this crate prints on one line beside the entry they describe. A blank one leaves a reader with the identifier alone where they were promised a sentence, and one carrying a newline renders as something other than what it is wherever it lands. The reasoning behind a target belongs in a comment, which is why the cap is a cap and not a paragraph. |
| an unrecognized key in a declaration | refused by name at every version this build knows the keys of, ignored above them | The leniency every state-root document has, and the one thing a *repository's* document needs beside it. A hand-written file's likeliest defect is a typo, and reading `manifset` as an absent `manifest` publishes an answer nobody declared — so a key is refused at the version this build knows what the keys are. A later schema's keys are not this build's to have an opinion on. |
| what a rendered declaration keeps | the declaration, and none of the comments | The value read carries no comments, because none were read: a `Declaration` is what the document declares. Stated in the contract and in the rustdoc rather than left to be discovered, since a caller who assumed otherwise loses the most valuable thing in the file. |
| where a producer declaration is read from | the identity's registered publication checkout, on its base branch — the same checkout, under the same condition, a script probe runs in | The two are one question: what a repository publishes is not a fact a branch under review gets to assert, and a declaration read off the branch a dispatch is authoring is a declaration that dispatch can rewrite. Reusing `probe::Checkout` rather than asking a second way is what stops the two answers drifting. |
| a repository with no checkout to read a declaration from | `DeclarationSource::Unreadable`, carrying the reason there is nowhere to look | It is the same state a checkout carrying an unparseable declaration leaves this build in: what this repository publishes is unknown. Answering `Undeclared` would say the repository was asked and said nothing, which nobody did. |
| a host rule's `declaration:` key | optional, `merge` (the default) or `ignore` | The amendment fixes the precedence and names `ignore` as how a host says "a target I do not consume"; `merge` is the default because a host that has said nothing about a producer's declaration has not said to ignore it. An optional key is safe here for the reason the whole document is read leniently: `releases.rs` declares no `deny_unknown_fields`, so an older `onevcs` reads past it rather than refusing the file. |
| the bound a declared target's probe runs under | `DEFAULT_PROBE_TIMEOUT_SECONDS` | The canonical schema has no place to state one — `probe` is a path and nothing else — so a declared target takes the same default a host document's target takes when it names none. A host that needs a different bound overrides the target, which is layer 3. |
| a declared target where the declaration names no `probe` | a human step, whose action names `release acknowledge` | The schema says a repository whose targets are answered some other way declares no probe, and "some other way" is the only other way this crate has: somebody records it. `HumanStep` is also what makes the absence observable — no `release-probed` event is emitted for one, which is how a journey proves nothing was run. |
| how an `InstructionTemplate` is read back out | `Deref<Target = str>`, `Display`, and `Into<String>` — the accessors `Prose` already has, and no named one beside them | The approved contract declares the newtype and its three checks and stops there. A consumer has to get the template out to hand it to its own engine, and the cheapest honest answer is the shape the newtype next door already uses, rather than a `source()` this crate would be inventing. |
| a template whose *variables* this crate does not recognize | accepted | The approved contract fixes nine variables and they are the **consumer's**: a plan node id, a branch, a landing commit — none of which onevcs has. A build refusing a name it did not know would refuse variables a consumer genuinely supplies, so the conversion checks that a template *parses* and stops. |
| a `Declaration` a caller built at a version below the one that declares `adoption_instructions` | refused where it is validated, naming the target and both versions | A *document* in that state is refused by name before it deserializes, so this covers only the caller who built the value. Without it `render_release_declaration` would write a file its own reader refuses by name — which is the one thing rendering promises not to do, and the promise is stated in the contract rather than inferred. |
| the host document's key for a host target's own template | `adoption_instructions`, the same spelling the declaration uses, with no `releases.yml` version bump | The approved contract says `ReleaseTarget` gains the field and does not spell the YAML key; one spelling for one concept is what stops a host writing the producer's name and getting nothing. No bump because `releases.rs` declares no `deny_unknown_fields` and the module already states that a document a newer build wrote loads on an older one. |
| rendering as a verb | there is none — it is a library call only | `onevcs release declaration . --toml > release-targets.toml` is the obvious thing a person would type and it deletes every comment in the file. A caller *producing* a declaration has no comments to lose and reaches `render_release_declaration` through the library, so the capability exists where it is safe and not where it is a footgun. |

### Proposals not built, because the approved contract is silent on them

Root cause 18 part D was approved as proposed. Three things an implementation reaches
for are **not** in it, and are recorded here rather than added — a shared surface six
repositories write against is not one to widen unilaterally.

- **A renderer on this crate's surface.** The approved contract puts one function in the
  *consumer*, "so a template cannot render differently in the two places", and fixes the
  nine variables it renders against — all of them the consumer's. A `render_release_*`
  here would be a second renderer with a smaller variable set, which is the thing that
  sentence forbids. If a onevcs-side render is ever wanted, it needs the variable set
  settled first, and that is a contract question rather than an implementation one.
- **A public constant for the name `producer`.** The contract fixes the *string* — a
  host template begins `{% extends "producer" %}` — and registration happens wherever the
  rendering does, which is not here. A `pub const` would be this crate exporting a name
  it never uses.
- **Refusing a template that is non-empty but blank.** The conversion is specified as
  "non-empty, at most 4000 bytes, and it parses as a minijinja template", so `"   "` is
  accepted. Refusing whitespace-only would be a fourth check, and every other blank-vs-
  empty rule in this document was decided at the contract rather than at the boundary.

### Why the registry has no release-targets key, and must not grow one

This is written down because it is the obvious next thing to reach for, and it was
reached for twice before it was decided.

The plan asked for an optional `releases: Option<PathBuf>` beside the registry's
`rules` key, and for the registry's version to rise by one. The version bump went
first: the registry is *shared host state* — one document per machine, rewritten in
place by whichever `onevcs` migrates it first — so a version an already-released
build cannot read does not degrade that build, it stops every verb on the host,
including on a host whose operator configured nothing. This repository has watched
exactly that happen: a suite run wrote a bumped registry into `~/.onevcs`, and every
`onevcs` command on the machine refused until an operator restored the file by hand,
twice in one day.

The optional key looked like the safe form of the same idea, and it is not. Every
`onevcs` already in the field declares `#[serde(deny_unknown_fields)]` on `Registry`
and always will — no amount of leniency added *here* can change what those builds
do. So an optional key is harmless only while nobody uses it. The first host to
configure a release target writes `releases: <path>`, and from that moment every
older `onevcs` on that host refuses the registry: the same host-wide outage, merely
postponed to the day somebody opts in, and arriving then as a mystery rather than as
a release note.

So the key is not defended, it is **not added**. The releases document is found at
`$ONEVCS_HOME/releases.yml` and nowhere else; the registry is not read for it, not
written for it, and not touched by the release surface in any state. The document an
older build is handed is byte for byte unchanged whether or not this host configures
release targets. The failure mode stops existing rather than being mitigated.

Relocating the file buys nothing that would pay for that risk. `ONEVCS_HOME` already
moves the whole state root — which is how this repository's own journeys point at a
scratch one — so every case a `rules`-style override would serve is already served.

The lenient reader stays, and is the more important half of that work: reading a
document a later build wrote, carrying its unknown keys back through a rewriting
verb, and never lowering a declared version are what make the *next* schema change
safe — including adding this key later, once the builds in the field are lenient.
What this release does is stop short of exercising it on the registry.

**A calendar version has to be written without leading zeroes.** The amendment's own
example writes a human-step version as `2026.8.23`, and `2026.08.23` is refused:
leading zeroes in a numeric identifier are not a semantic version, and the whole
point of the check is that two releases are compared by semantic-version ordering.
It is stated here because it is the one place an operator meets the rule as a
surprise.

## The pool of warm worktree slots, and the shapes its amendment left to inference

The pool is an **approved amendment** in `docs/contract.md`: the host file
`$ONEVCS_HOME/workspaces.yml`, the `Span` and `Bound` grammars, the types and the four
library reads, the two verbs, exit code `4`, the stored slot shape, the idle proof, the
placement order and the return — held to the code by
`the_amendment_declares_the_pool_surface_it_added`,
`the_workspaces_fixture_round_trips_and_its_absent_keys_are_the_shipped_defaults`,
`a_span_is_digits_then_one_unit_letter_and_everything_else_is_refused_by_name` and
`a_bound_is_unlimited_or_an_integer_in_every_spelling` in `tests/contract.rs`, and driven
through the compiled binary by `tests/e2e/pool.rs`. What is recorded here is what the
amendment left to inference.

| Item | Inferred shape | Why |
| --- | --- | --- |
| what surplus shedding measures against | the **file's** pool — the matching rule, else `default:`, else the shipped `0` — never `--pool` on an open or `ONEVCS_POOL` in the environment | The manager's ruling. Read literally, `session open --pool 0` would first shed every idle slot before placing one session fresh, wiping the warm pool a single opted-out session was meant to leave alone; an `ONEVCS_POOL` a node exports to a dispatch would do the same. Both are per-process, so both govern only where *that* session is placed. `a_broken_slot_is_recreated_in_place_and_a_lowered_pool_sheds_surplus_idle_slots` drives `--pool 0` and `ONEVCS_POOL` against a warm pool and shows every idle slot still there. |
| the file's own types | `pub mod workspaces`, exporting `WorkspacesFile`, `WorkspaceDefault`, `WorkspaceRule` and `Maintenance` beside `Span` and `Bound` | The amendment's first draft named the reads and not the parsed file. The contract suite has to hold the `workspaces.yml` example to the types, which an integration test can only do through public ones — the precedent is `rules::RulesFile` and `releases::ReleasesFile` — and a consumer reading `maintain:` for a differently-shaped host file reuses the one `RuleMatch`. Confirmed by the manager and recorded in the amendment. |
| a broken slot in `WorkspaceCapacity` | counted in `slots`, in none of `idle`, `in_use` and `maintaining`, listed in `ineligible` as `broken` or `no-lender` — or `other-lender` where its record or its clone names another checkout — and in `admits` and `admitted` unless it is another checkout's | `idle` has to mean idle for the request. A broken slot of this checkout, or of no lender, is still takeable — the session that takes it recreates it in place — so the two answers about admission count it, and `ineligible` says why `idle` does not (onevcs#439). |
| which takeable slot an open prefers | idle before broken; among the idle, the pinned branch's most recent slot, then the lowest number | Recreating a broken slot cuts a clone and a worktree from nothing, which is what a warm slot exists to avoid, so a slot that is already warm wins. The pinned branch's predecessor's slot is the amendment's; the lowest number after that keeps the pool dense so a shed removes from the top. |
| what recreating a broken slot keeps | its clone, whenever the clone is still a repository, with every ref it retains: an unreadable record is rewritten beside it, a lost worktree is cut again from it; only an unusable clone is removed | The amendment says recreated in place, and a slot's clone is where a branch the hand-back could not copy lives, so recreation rebuilds what is broken and no more. A slot whose record is unreadable is rebound to the checkout its clone borrows objects from — read off `objects/info/alternates` — or to the requester where that cannot be read, since the alternates are what the clone actually reads through. A slot with no readable record is judged against the requester's checkout at a placement and the publication checkout at a prune, so one whose clone holds nothing those checkouts do not reach is still pruned rather than standing for ever. |
| what `pool prune` removes | every slot nobody is in — idle, or broken — whose clone retains no branch; a broken slot whose clone cannot be asked is kept, naming that | The amendment says idle. A broken slot is takeable the way an idle one is — the next open recreates it in place, keeping its clone and every ref it retains — so a prune that kept a broken slot retaining nothing would keep exactly what the next open would rebuild from nothing, and the same retained-branch test decides both. |
| a slot whose last session a publication closed | returned on that session's behalf by the next open that takes it, through the same steps its own close takes; refused over stray work exactly as that close would be | A publication closes the record and leaves the return to `session close`, so between the two the slot reads idle with the closed session's branch still checked out. A tree no record of the slot names is reset without preserving anything, which is the answer reclamation gives a run root no record names. A slot in that state with a live process inside it is skipped rather than taken, by the same census the close refuses on. |
| what a closed slot session's tree is | its own until the slot is returned or a later session takes it, and nobody's on its behalf afterwards | `Record::tree_is_its_own` is the one place that decides it, asked by `spent`, `holds_unpublished_work`, `adopt` and `close`, so none of them reads a later session's uncommitted work as the closed session's, counts that session's worker as the closed session's occupant, or commits it onto the closed session's branch. |
| another session's retained branch in a slot's clone | not this session's stray work | A branch an earlier hand-back could not copy is answered for by that session's own record and listed by `recoverable`; a close that refused over it would make the slot unreturnable by anyone but the operator who resolves the divergence. Every other branch a slot's clone holds at a close is this session's own. |
| the branch refs a return deletes | the session's own where the hand-back copied it, and nothing else | The amendment's rule, kept narrow: a stray branch the checkout took stays in the clone until the lender reaches it, where the next return's stray check passes it over, and `pool prune` judges a slot by what its lender does **not** reach. |
| `slot.json`'s `started` | the crate's own `ProcessStart`, a transparent non-zero integer | The amendment writes `<ProcessStart>` and the session record already serializes one as its `owner_started`; a claim is checked against the running process by exactly the comparison `Record::owner_is_running` makes. |
| a `delete` entry's shape | a relative path with no `..` component, refused at load; an entry that is itself a symlink is unlinked rather than followed, and one reached *through* a symlink is refused at the return, naming the link | The amendment says relative and inside the worktree, and the document can only be held to that lexically: a link on the way to the entry could carry the removal anywhere, so the filesystem is held to it where the deletion happens. Only an ignored link can be on the way, since an untracked one is committed with the rest of a dirty tree before anything is deleted. |
| what `pool prune` calls retained | a local branch of the slot's clone whose tip the lender does not reach | The same test the close uses to decide whether stray work is stranded, so the verb that keeps a slot and the close that leaves a branch in it cannot disagree about what is worth keeping. |
| `PoolExhausted` and `FailureKind` | no new kind; `FailureKind::of` answers `Invalid` | The vocabulary is fixed across three libraries and routes what became of a publication; a pool refusal is never one. `session open` answers `4` from the error's own kind, and `workspace_capacity` is the typed form of the same answer. |
| the exit code | `4`, from `session open` alone | Its own code beside `1`, `2`, `3` and `70`, because a caller that queues on it has to tell "come back later" from "this request was wrong" by `$?` alone. |

## `pool maintain`, and the shapes its amendment left to inference

The maintenance verb is the second pool amendment in `docs/contract.md`: `pool_maintain`,
its report types, the usage line, the exit codes, the one-slot rule and the order one
identity is maintained in — held to the code by
`the_amendment_declares_the_maintain_surface_it_added` in `tests/contract.rs` and driven
through the compiled binary by `tests/e2e/maintain.rs`. What is recorded here is what the
amendment left to inference.

| Item | Inferred shape | Why |
| --- | --- | --- |
| a busy slot | `Unavailable { holder }` for a live claim, occupancy or process | Busy slots may become available later; `Broken` names persistent damage. |
| `Claimed.by_pid` where the holder has not stamped its pid | `0` | The holder writes its pid the instant after the kernel grants the lock, so a reader can arrive inside that instant; `0` names no process an operator could look at, which is what an unknown holder is, and the next call reads the stamp. |
| which slots one run visits | the ones the survey found, after the shed, in number order — a slot cut while an earlier one was being maintained is left for the next call | A survey is one read; re-reading the pool after every command would have a run chase opens for as long as they kept coming. Each slot's *state* is still read when its turn comes, because a slot idle at the survey may be a session's by then. |
| the artifact | one `log` artifact per ran command, standard output first then standard error, stored even when empty | `Output::combined`'s order, for the reason it gives: interleaving is not recoverable from two captured pipes, and what matters is that the whole run survives. Stored even when empty so `log` is `None` only where storing failed, which is warned about on stderr. |
| a command that cannot be started | `Failed { exit: None }`, with the spawn failure in the log, and the attempt recorded | A missing program is the host's maintenance being misconfigured, and it is no more worth retrying on every tick than a command that fails. |
| a timestamp of the right shape naming no instant | due | The record's conversion holds the shape and not the calendar. What such a stamp fails to prove is that the slot was maintained recently, and a slot nothing can prove maintained is one that is not. |
| the occupancy lease during a run | held exclusively for the duration of the command, beside the claim | The claim is what `open`, `prune` and the shed read; the exclusive take is what `remove` proves nobody is inside on, and holding it is what a prune meeting the slot mid-command refuses on rather than reasoning about. |

## Mergeability and cancellation, and the shapes their amendment left to inference

The amendment "An armed merge the host confirms is conflicting ends at once, and a caller
may cancel a publication" in `docs/contract.md` fixed `PublicationCancellation`,
`publish_with_cancellation`, `FailureKind::Cancelled` and its wire word `cancelled`, the
conflict rule, and "a mergeability read on `RemoteHost`, defaulted to `NotImplemented`". The
four rows below are what it left to inference. Each was put to the manager and **approved**
(plan `accepted-followups-1002`, correlation `c-eb1b9501c671f59930c6b20ee2f069cd`), the first
with the one change recorded in it. `the_cancellation_amendment_declares_its_surface_and_the_conflict_it_ends_a_watch_on`
in `tests/contract.rs` holds the amendment to the code, and `tests/e2e/publication_watch.rs`
drives every row.

| Item | Inferred shape | Why |
| --- | --- | --- |
| what the mergeability read answers | `#[non_exhaustive] pub enum Mergeability { Mergeable, Conflicting { reported: String }, Unknown }`, exported from the crate root and not serialized | The watch needs three answers, not two: "not computed yet" must keep waiting and only a confirmed conflict may end it as `SyncConflict`, which an `Option<String>` would fold together. `reported` is the host's own words, so the refusal quotes what the host said. `#[non_exhaustive]` is the manager's change: a later state (blocked but clean, say) is then not a breaking change, and the watch reads anything but `Conflicting` as no conflict. |
| the method's signature and default | `fn mergeability(&self, cr: &ChangeRequest) -> Result<Mergeability>`, defaulted to `Err(NotImplemented { operation: "RemoteHost::mergeability" })`, which the watch reads as no conflict | The same additive shape as `merged_at`; reading the refusal as "nothing said" keeps every existing host on today's behaviour. `GitHub` reads `gh pr view --json mergeable,mergeStateStatus` and refuses a missing or unrecognised `mergeable`, rather than guessing either a conflict or a clean merge. |
| the error a cancellation travels as | `Error::Cancelled { reason: String }`, rendering `publication cancelled: {reason}`, with `FailureKind::of` answering `Cancelled` | `FailureKind::of` maps errors, so the kind needs an error to map from; one `reason: String` is the shape every sibling variant has. `Error` is `#[non_exhaustive]`, so adding it is not itself breaking — the `FailureKind` variant is. |
| the exit code | `75`, `EX_TEMPFAIL`, from `FailureKind::Cancelled::exit_code` alone | Beside `1`, `2`, `3` and `70` for a publication (and `4` for `session open` and the retirement verbs), and different from all of them, so `$?` alone never reads a cancellation as a verdict. The command line never produces it; only a library caller can cancel. |
| the repository side's hook | `Vcs::publish_with_cancellation(&self, token, request, hosting, cancellation) -> Result<Publication>`, defaulted to `self.publish(..)`; `Git` overrides it | The contract allows a defaulted `Vcs` method behind the free function. Delegating keeps an outside implementor compiling and publishing; **a backend that does not override it cannot be cancelled mid-watch**, which is the honest answer of one that cannot stop. |

## The cause of an `unknown` keep, and the shapes its amendment left to inference

The amendment "A branch kept as `unknown` names the read that failed" in
`docs/contract.md` fixed `UnknownCause`, `Retirement::cause`, the `cause` key and the
`keep / unknown: …` line. The rows below are what it left to inference. The first was put
to the manager and **approved** (plan `accepted-followups-1002`, correlation
`c-f919384b0f4976d68be892d543bbc94a`). `the_unknown_cause_amendment_declares_its_surface_and_the_json_and_line_it_spells`
in `tests/contract.rs` holds the amendment to the code, and `tests/e2e/retire.rs` drives
each kind of read through the binary.

| Item | Inferred shape | Why |
| --- | --- | --- |
| where the cause lives | `pub cause: Option<UnknownCause>` on `Retirement`, beside the fixed accessor `Retirement::cause(&self) -> Option<&UnknownCause>` | Every other field of `Retirement` is public and it is built by struct literal outside the crate — `onevcs-testing`'s journeys and `tests/contract.rs` among them — so a private field would leave it constructible nowhere but here. |
| which read a cause names where several failed | the first the classification met: the base, then a live holder, then the places in search order (a directory the census could not list first), then a worktree, then a copy's history, then the host | A classification stops at the first read it cannot make, so the first is the one that decided `unknown`; the rest were never asked. |
| a document kept `unknown` with no cause | read, as one naming no cause, and its line is `keep / unknown` | That is what every document written before the field said, and refusing it would refuse a verdict an older build recorded or a consumer checked in. A cause beside any other reason is refused. |
| a host answer that failed earlier in the same pass | asked again rather than reused | A pass that heard the host fail while checking a recorded verdict derives afresh, and reusing a bare failure would leave the cause no error to name; asking again names the one the host gives now. |
| the cause when a branch's copies kept moving past every re-read before a deletion | `copy`, the branch, and how many reads saw it move | No one place failed to read; the copy moving under each read is what left the class undecided. |

## One public item the contract does not name, and why it is not an inference

`provenance::SUBJECT_LIMIT` — the length a publication holds a commit subject to.
The contract names neither the constant nor the module, so this is the one place in
the crate where a public item exists that it does not list, and it is recorded here
rather than passed over.

It is not a shape somebody inferred: the **operator** raised the limit and directed
that `onepipeline` read it at `onevcs::provenance::SUBJECT_LIMIT` to validate a
plan's titles at load, before a publication would meet the same rule. A consumer
that restated the number instead would be a second copy of the rule that drifts the
first time it moves, which is the failure the rest of this file exists to prevent.

The exposure is the narrowest that gives the path: `provenance` is `pub mod`, and
**every other item in it is `pub(crate)`** — the trailer vocabulary, `Trailers`, and
the readers and writers around it are all still private. Widening any of them, or
naming the constant in `docs/contract.md`, is a contract amendment and not a
decision to take in passing.

## One head, one change request: what the contract leaves to inference

The contract has a publication resolve a head's open change request whatever its base, by
`RemoteHost::find_open_changes_from`: when one is reused and moved, and when several are
refused, are its rules and are not restated here. What was inferred beside them:

- **A base the host does not report, or reports as no branch name git accepts, refuses the
  listing**, never answered with the base somebody asked for.
- **A move carries the publication's `--body`/`--body-file` in the same write**, and records
  `change-retargeted` on the publication's own stream with the payload `change retarget`
  records.
- **`publish-branch` resumes a verified change only while it is still into the base
  it was verified against.** One moved elsewhere takes the whole path, which moves it
  back.

## Open questions for the planner

These are reported rather than resolved. One that has since been resolved is kept
here, struck through and answered, so a reader meets the decision where the
question was:

1. **`Check.status` and `Check.conclusion` are untyped.** The contract fixes the
   field names and says `required: bool`, but enumerates no value set for the
   other two, and the vocabulary differs per host — which is the thing this crate
   exists to abstract. They are `String` and `Option<String>` today, so nothing is
   invented; a host-neutral enum (say `queued | in-progress | completed` and
   `success | failure | cancelled | skipped | neutral`) would be a contract
   amendment, not a local decision.
2. **`EventKind` is closed over this crate's kinds.** The envelope is shared and
   its `source` admits `agentgraph`, `vcs`, and `pipeline`, but the contract only
   enumerates the kinds `onevcs` produces. So this crate can *read* another
   source's envelope only if the kind happens to be one of its own. That is fine
   for a producer and for `onevcs events`; a consumer that merges all three
   streams (`onepipeline`) needs either its own superset or an `Other(String)`
   fallback variant here. Worth deciding once, across the three repositories,
   rather than three times.

   **Half-answered, and only for the readers.** An envelope whose `kind` this
   build has no word for no longer makes that *line* unreadable: the readers pass
   it over as a kind they do not act on, and every other check the envelope is put
   to — the version it declares, the stamp it is ordered by, the stream it belongs
   to — is asked of it exactly as before, so a torn line is still the gap it always
   was. What decided it was not a merged stream but this crate's own history: two
   kinds were deleted in 0.11.0 and 30% of the streams on the consuming host became
   one refusal per line, most expensively in a status read that walks every stream
   there is. **Answered by the shared envelope.** `onemessagebus`'s `Envelope`
   carries `kind` open, as the string it travels as, so a consumer that has to know
   *which* foreign kind it read reads it there. `EventKind` still names only what the
   contract names, and is what this crate's readers ask of that string.
3. **The bounded-payload constants are documented but not exposed by this crate.**
   The contract fixes truncation at 4096 bytes with `"truncated": true`, and the
   envelope at `v: 1`. Neither is a public item the contract names, so `onevcs`
   exports neither. The bound is `onemessagebus::MAX_PAYLOAD_TEXT_BYTES`, public
   there, which is where an implementer finds it.
4. ~~**The provenance trailers are spelled by this crate and named by nothing.**~~
   **Resolved: the prefix is configurable, and the keys are no longer an
   inference.** They are an approved amendment, so they are written into the
   contract and nowhere else, and this entry deliberately repeats none of it. What
   belongs here is only why it left this list: a spelling nothing named is not a
   question a *reader* of this crate can answer, and the answer that generalizes is
   a hook rather than a second spelling this crate knows about.
5. ~~**`Scope::Repo` is reached by where a command is run.**~~ **Resolved: it can
   also be named.** `onevcs recoverable --repo` takes the value `publish-branch
   --repo` takes, through the same resolution, and scopes the answer to that
   identity wherever it is run; the row and usage block for it are above. Without
   it, run inside a registered checkout it answers for that repository and run
   anywhere else for all of them, as it always did.
6. **Holder enumeration does not go through the seam.** `session_holders` reads
   this host's session records, which is what `onevcs session holders` has always
   done and is why the two are one path — but it means a session a supplied `Vcs`
   opened into its own state is not in the list, the one place a session that
   implementation opened is not first-class. Closing it means a method on `Vcs`,
   which every implementor would have to write, so it is a contract amendment and a
   breaking release rather than a decision to take in passing.
7. **The filter grammar has no version, and one cannot be added from here.** Every
   other serialized shape in this crate is versioned, and each of those is written
   and read by this repository alone. A filter is written by whoever configures a
   run and read by `onevcs`, `oneagentgraph`, and `onepipeline`, so a `version` key
   one of them writes and the others refuse is the shared grammar ceasing to be
   shared. It is refused here like any other key the grammar does not have, which
   is what makes an unversioned document fail closed rather than half-read, and the
   amendment in `docs/contract.md` records the constraint. Versioning it is a
   proposal to raise with the contract owner across the three repositories — one
   spelling, one meaning for an absent version, one answer for what an older build
   does with a newer document — not a decision to take in passing.
8. **`onevcs publish-branch` is a verb the approved text does not name.** It
   closes a state the contract left with no verb at all, and the shape above is
   the one the downstream adoption node was written against — but the approved
   text is committed verbatim and an extension to it is the contract owner's to
   approve, so it is recorded in this document rather than written into
   `docs/contract.md` beside the amendments that were. Confirming it means one
   amendment naming the verb, its four options, and `recover`'s `--title`,
   `--body`, and `--body-file`; until then the surface is held to *this* record,
   which is what keeps the parser and a written-down surface reconciled rather
   than the verb being undocumented.
9. **A change request's URL is resolvable only through the event stream.** The URL
   is the host's name for a change, and nothing on the branch carries it — this
   crate reads a `<prefix>Change-Url:` trailer that something else may have written
   and writes none of its own. So `onevcs status URL` finds the work by the
   `change-opened` event the publication recorded, which means a change request
   opened by anything but this host's `onevcs` cannot be looked up by URL here.
   Closing it means either a `RemoteHost` method that reads a change request by its
   id — a required method every implementor would have to write — or a trailer this
   crate writes on the branch it publishes, which changes the bytes of every
   publication commit. Both are contract amendments rather than decisions to take
   in passing.
10. **`onevcs` stamps none of the envelope's reserved label keys.** It stamps
   `session` and `identity`, which are free-form extras, so a filter naming
   `run_id`, `node`, `step`, `member`, or `persona` admits nothing this crate
   produces — correctly, by the grammar's own rule, and the same answer a consumer
   would get from any producer that did not know the run around it. Whether a
   session should learn them (from its opener, or from the environment a run sets)
   is a question about what a session knows, not about filtering, and it would
   change the bytes of every stream — so it is reported here rather than taken in
   passing.
11. **The branch-keyed verbs now take a body, and the approved text says they do
   not.** The contract's sentence — "Neither branch-keyed verb takes one: `recover`
   and `publish-branch` are reached by an operator naming a branch, not by a caller
   that drafted a body" — was written when the only caller drafting one published
   through a session token. It no longer holds: bodies are drafted out of band, most
   branches on this host land through `publish-branch` after a run has ended, and a
   change request opened that way carried nothing a reviewer could read. So both
   verbs take `--body`/`--body-file`, and both hand it to the publication path
   unchanged. Nothing else moved — no body is composed when none is given, and the
   provenance trailers stay on the commit — so confirming this means one amendment
   striking that sentence, not a new shape to approve.
12. **A pinned branch that already exists is continued, and `base` is the branch a
   session publishes into rather than the one it is cut from.** The contract spells
   `onevcs session open REPO [--branch B] [--base B]` and leaves what a pin means to
   inference. It was read as "cut this name from that base", and a pin naming a
   branch that already carried work was refused — so the only way a caller could
   express "continue this work" was to pass the branch as its own base. That session
   then published the branch into itself: `nothing to publish: the base already
   carries this branch's content`, whatever it had committed. It stranded four
   workstreams across three runs on one host, each recovered by hand. So a `--branch`
   naming a branch a checkout of the identity or origin already carries now opens the
   worktree at that branch's tip, `--base` is what the work is merged with and
   published into, and `--branch` equal to `--base` is refused by name. A `--branch`
   naming nothing is unchanged. The three shapes a caller can have written are
   therefore: a pin naming nothing, which behaves exactly as before; a pin naming an
   existing branch, which was a refusal and is now a continuation; and `base ==
   branch`, which was the workaround and is now a refusal naming the spelling that
   replaced it. Confirming this means an amendment saying what the two options mean,
   not a new shape to approve — no public item changed.
13. **`Recoverable` gained two fields, and the contract lays out none of its
   fields.** `held_by` and `net_negative` extend the inferred shape recorded in the
   first table rather than any approved text, and they are what make the row's
   `recover_command` honest: a report whose value is that its output can be trusted
   without checking offered a command that would have published a branch a live
   agent was still writing to. Both are optional and omitted when empty, so nothing
   that reads the old document reads a different one — but a field added to a
   published struct is a constructor break for anyone building a `Recoverable` by
   hand (`onevcs-testing` does, and moved in the same change). Confirming it means
   one amendment naming the two fields and the four types they carry, not a new
   answer to approve.
14. **`HeldBy.token` became optional, and `Holding` gained `publication-running`.** A
   branch whose `publish-branch` or `recover` was running read as idle preserved work,
   because only an open session could hold one, and a stop guard reading `held_by`
   refused a turn over a publication that was in flight. A publication holds no session,
   so its hold names no token: `token` is `null` exactly when `holding` is
   `publication-running`, and `worktree` is the publication's own workspace. Changing
   the field's type is a break for anyone constructing or matching a `HeldBy`
   (`onevcs-testing` does, and moved in the same change), and a reader that required a
   token string meets `null` on this one hold. Confirming it means one amendment naming
   the nullable token and the third value, not a new answer to approve.


### Recovery detail

The recovery detail amendment in `docs/contract.md` is authoritative. `Recoverable`
adds `tip: Option<String>` (always serialized, null only for an unreadable branch
ref, defaulted on read). `Selection` adds `detail: Detail`, defaulted to `Full`, and `branch: Option<String>`, the one branch asked about, omitted when `None`.
`Detail::{Full, Decision}` serializes in kebab-case. The CLI adds
`recoverable --detail <full|decision>` with default `full`. Decision preserves all
semantic fields and the recovery command; only the presentation omissions named
in the contract are permitted. Sweep uses recovery's semantic proof to retain
session labels for preserved but unlanded work.

The non-default `onevcs/testing` feature is test-support persistence wiring for
`onevcs-testing`'s real-Git recovery fixture generator. Its hidden module writes
the production registry, record and envelope types; it selects no alternate VCS
implementation and changes no default-build interface. Manager ruling
`c-8c93437fae9b6ae18b6a1387e3f29280` approved this bridge so the producer and
onepipeline can generate the same complete workloads in process.

`onevcs-testing`'s `history` module is the second generator, and its one source: a
consumer that measures what it asks of onevcs over a host's history imports it and never
restates how a stream is stored. The plan that asked for it fixed this surface.

```rust
pub struct HistoryShape {
    pub repositories: usize,        // registered identities, each a real local git repository
    pub sessions: usize,            // closed sessions with a recorded event stream
    pub bytes_per_session: usize,   // mean recorded bytes; the spread is the generator's own
    pub undecided_branches: usize,  // recorded branches whose landing no record settles
    pub seed: u64,                  // same shape and seed: same recorded facts
}
pub struct HistoryBranch {
    pub repository: String,   // the identity, hosted in form: github.com/synthetic/...
    pub branch: String,
    pub head: String,         // the branch's commit
    pub change_url: String,   // its open change request's address
    pub session: String,      // the session that opened it
}
pub struct History {
    pub home: PathBuf,        // a complete ONEVCS_HOME, used where it was written
    pub git_config: PathBuf,  // routes the synthetic addresses to the local repositories
    pub undecided: Vec<HistoryBranch>,
}
pub fn write(root: &Path, shape: &HistoryShape) -> onevcs::Result<History>;
```

Inferred beyond it: the three types derive `Debug`, `Clone`, `PartialEq` and `Eq`; `write`
refuses a root that holds anything, a shape of no repository, and one with more undecided
branches than sessions; and the hidden bridge gained `write_release`, which records a
release where a session's reader looks for one.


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

## Private-term levels and `boundary sanitize`, and the shapes their amendment left to inference

The amendment beside *Host public phrases* in [`contract.md`](contract.md) fixes the
inputs, the three answers and their exit codes; these shapes it left open, and are
recorded here rather than invented silently.

- **The `surface` words of `unfixed` and of a refusal** are `SanitizeSurface`'s
  `text`, `path`, `metadata` and `locators` — the check's own `Surface` words for the
  first three, and the amendment's `locators` for the fourth. A refusal's `surface` is
  the first `unfixed` entry's, in the order rewritable lists, fixed lists, locators.
- **`locators` in an answer is omitted when the input gave none**, so the amendment's
  own example answers read back byte for byte, and a caller that sends locators always
  gets the list back at the same length.
- **`boundary terms`' answer is an untagged `TermsAnswer`**: `{"terms": [...]}` at exit
  0, or the unavailable verdict at exit 2. A replacement that itself carries a term
  makes it unavailable (`replacements`), as it does `sanitize`, because a caller would
  otherwise act on a replacement the check would refuse.
- **Merging two checkouts' chains is per rule identity** (mode, case rule, and the term
  normalized and folded unless case-sensitive), so a term two identities' checkouts
  resolve differently is rejected too, not only one identity's two checkouts.
- **"The levels of the repository being published"** for a body or a reply is one more
  chain: the published identity's committed declaration (its replacements and phrases),
  the directories above each of its registered checkouts, and the fallback, beside the
  chains of the identities the write's scope selects.
- **A level term's evidence identity** is the level's directory, `caller` for a caller
  entry, and a locator refusal's evidence is `Evidence::Term` on the `metadata` surface
  with `at` = `locator <i>`, since `Evidence` has no locator variant to add without a
  second public change.
- **The diagnostics line of a sanitisation** adds `levels`, `replacement_us`,
  `matcher_builds`, `replacement_passes` and `rematches`; every other check's line is
  byte for byte what it was.
- **`boundary/keys.rs` keeps the normalization key** (NFKC, default-ignorables removed,
  lower case) because derivation compares *names* before any matcher exists and the
  `privateterms` crate does not export its key. It searches no text.

## Who the authenticated author of a standing comment is on GitHub

The contract says an owned standing comment has "the authenticated author" and does
not say how a viewer's login is compared with a comment's author. GitHub's GraphQL reads
a comment written with an Actions token as the `Bot` `github-actions`, and that token's
viewer is expected to read `github-actions[bot]` (inferred, not observed), so the
comparison has one exception:

- A viewer reading `github-actions` or `github-actions[bot]` owns a comment whose author
  is a `Bot` reading either spelling, and nothing else. A `User` named `github-actions`
  is not the bot.
- Any other viewer owns a comment whose author reads exactly its login, whatever the
  author's type. So a user token and an app reading the same login are not told apart,
  and another app's viewer reading `my-app[bot]` does not own a `Bot` author reading
  `my-app`.


## Sealed session boundary details

The sealed-session amendment fixes `Candidate`, `Released`, `ReleaseMessage` and the
provider-based entry points. `Session.sealed_bundle` is the close outcome because
`close_session` already returns `Session`. CLI parsing follows the existing pattern:
`SessionOpenArgs` gains `sealed_root: Option<PathBuf>` and `from_bundle: Option<PathBuf>`;
`SessionReleaseArgs` carries `token`, `tree`, `subject` and `body` as the command names
them. The bundle reader requires a single branch, infers its name when none is supplied,
and refuses an explicit different branch or a branch-name proposal. Slashes in the
bundle filename become hyphens, matching the repository's flattened branch convention.

The amendment says preserving an unreleased sealed session refuses, and `preserve` names
a branch rather than a session. It is read as refusing where the open session holding the
branch, one no retry superseded, is sealed and unreleased, or where the head it would
push reaches a commit of any unreleased sealed session of the repository. A closed or
superseded attempt whose commits that head does not reach refuses nothing.

The session record carries one optional internal key the amendment does not list,
`sealed_commits`: the ids of the commits an unreleased session's branch held that shared
space did not, written at close beside `sealed_bundle` and omitted when absent. The close
removes the clone and a later attempt overwrites the bundle, so nothing else can say
afterwards which commits were that attempt's. The record stays at version 4: a build that
predates the key keeps it when it rewrites the record and refuses as it always did, where
a new version would stop that build reading any session on the host. The golden
`session-record-v4-sealed-closed.json` holds the shape to its writer.

An attempt with no recorded commits, whose clone cannot be read either, is judged on its
own branch by elimination: `preserve` goes ahead only if every commit the push carries is
a released one or was already shared when a sealed session opened. Other branches are not
held up by it.

## The commit and artifact reads, and what their contract left to inference

The plan fixed the types and signatures of `named_artifacts`, `commits`, `merged_change`
and `history::commit_facts`, and said "these structs are `#[non_exhaustive]`" without
saying which. Four things were inferred, and the amendment states each as built:

- **Only the five answer structs are `#[non_exhaustive]`.** A non-exhaustive request
  could not be built outside the crate without a constructor the contract does not name,
  so the three requests stay exhaustive.
- **The revision is the first page's `ETag`, and the answer claims that page alone.** New
  artifacts arrive at the top of a newest-first listing, so only that one request is made
  conditional — which keeps a repeat with nothing new at one uncharged request. A 304
  verifies the newest page and nothing older (an older artifact can still expire), so the
  answer field is `newest_page_unchanged` rather than the plan's `unchanged`, by the
  manager's ruling. `charged` counts every response but a 304, which is
  the rule GitHub states for its primary allowance.
- **`--max-pages` defaults to 10** on the command line (a thousand items, past the 516
  `budget-results` artifacts the plan measured), and `0` is refused before any request as
  `runs`' `--limit` out of range is: exit 1 with the failure object.
- **A SHA-256 repository's `commit_facts` is refused**, because `CommitSha` is the
  contract's 40-hex commit and widening it would move every host answer's schema.

## Working-tree reads and change-request history, and what their statement left to inference

The plan fixed the names, signatures and variants of `worktree_root`, `worktree_files`,
`shallow_remedy`, `ChangeNumber`, `change_head`, `fetch_changes`, `FetchedChange` and
`ChangeFetch`, and left these open. Each is built as stated here and recorded in the
contract's history section:

- **Derives.** `ChangeNumber`, `WorktreeFile` and `WorktreeFileKind` are `Copy` where
  they can be, and all three are ordered and hashable, so a caller can sort, dedupe or key
  by them; `FetchedChange` and `ChangeFetch` are `Clone + PartialEq + Eq`. Only
  `ChangeFetch` is `#[non_exhaustive]`, as stated; no struct is, so a caller can build a
  `ChangeNumber` or a `WorktreeFile` to compare against.
- **`worktree_root` of a path that does not exist is an `Err`**, not `None`: `None` says
  "inside no working tree", which a missing path has not been asked. A bare repository
  and a `.git` directory answer `None`.
- **`worktree_files` takes any directory inside the tree** and lists the whole tree from
  its root, because the statement says the paths are relative to the root.
- **The host is GitHub's where either spelling of `origin` is.** `UnsupportedHost`'s
  `identity` is the URL git fetches from, normalized as `checkout_state` normalizes it —
  so a GitHub origin rewritten to a mirror is still fetched from, through the rewrite.
- **Duplicates in `fetch_changes`' input are each answered**, with one fetch made for the
  number; an empty input answers an empty list without consulting `origin`.
- **An `origin` whose URL is blank is an `Err`**, as for `checkout_state`, not `NoOrigin`.
- **`detail` is git's message with URL user information and credential-shaped values
  removed**: git prints the URL it was configured with, and a token can be spelled into it.

## Links from recorded facts, and what their statement left to inference

The plan fixed `LinkRequest`, `LinkAnswer`, `web_link`, the command's two documents and its
exit codes. These were inferred, and the contract's amendment states each as built:

- **A link to lines carries `?plain=1`**, for every file rather than by extension: GitHub's
  rendered view of a Markdown file has no lines, and the parameter changes no other page.
- **`commit` takes any revision**, since a value that cannot be a revision is what the plan
  calls `invalid`, and a branch or tag name can be one.
- **A change number of 0 is unreadable input, exit 2**, because `ChangeNumber` cannot hold
  one; so is any other request that is not a `LinkRequest`.
- **An unknown key of a request is ignored**, as the serde attributes the plan fixed read it.
- **A path of three segments whose first holds no `github.com` is `no-web-host`**, whether
  it was an identity on another host or a relative path: both have the same answer.

## A commit's patch, and what its statement left to inference

The plan fixed `history::patch`'s signature, prefixes, lack of colour and independence
from a person's configuration. Three things were inferred, and the contract states each as
built:

- **Attributes do not apply, a committed `.gitattributes` included.** Git reads that file
  from whatever is checked out, not from the trees compared, so honouring it would give one
  commit different bytes on two checkouts, and a text file marked `-diff` no patch at all.
- **Object ids are written in full**, because git's abbreviation grows with the repository.
- **An object a partial clone lacks is an `Err`**, since fetching it would contact a host.

## What a host says about several repositories, and what its statement left to inference

The plan fixed `InspectManyRequest`, `RepositoryInspection`, `inspect_repositories` and
`boundary inspect --refresh`. These were inferred, the first two approved by the manager, and
the contract's boundary amendment states each as built:

- **`Hosting::ask_together` is a public addition**, because `inspect_repositories` takes
  `Providers`, whose `Hosting` otherwise only hands out a host for one repository. It is
  defaulted to `NotImplemented`, so an implementation without it still works, asked about
  each repository in turn; a warning on stderr says so, because a wrapper that forgets to
  forward it otherwise costs its callers the single question in silence. It names each
  repository by `host_query::RepositorySlug`, so a malformed name cannot reach a question
  about several; `inspect_repositories` answers such a repository itself, as `Unknown` and
  `Unreadable`.
- **`kept` is false where no kept answer was used**, a rule's declared visibility, a
  repository with no host and one that cannot be resolved included: nobody was asked, and
  asking again could not change it. It is true where what a merge requires was asked and
  the visibility was not.
- **A kept visibility is not asked about while what a merge requires is**, so two processes
  within a day answer alike whichever of them asks for the checks.
- **Unhosted is `Unknown`**, even where a rule since removed left an override recorded: what
  a rule once set is never an answer.
- **A question GitHub did not answer leaves a kept answer standing**, a refresh's included.
- **`inspect_repository` still asks GitHub's REST API, and GraphQL once that goes
  unanswered**; `inspect_repositories` sends its one GraphQL query and no second request.
