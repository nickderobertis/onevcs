# The compatibility project

Instructions that are true of `compat/` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

## What it is for

A claim the crate next door cannot make about itself: that a pinned build of
`onevcs` **already in the field** goes on reading what this build writes — its
streams, and the state it leaves on a host they share — as far as that build's own
readers reach.
A released build carries its own copy of the envelope types, from before they were
`onemessagebus`'s, so asserting that from the current sources would only ask this
build about itself. So the dependency here
is the released crate from crates.io, at a pinned version, and the fixture is the
one `docs/contract.md` declares — the same document `crates/onevcs/tests/contract.rs`
holds this build's own serialization to, so the two ends meet on one text rather
than on a copy of it.

How far a release's readers reach is a property of the release, and the claims below
say which. An added envelope *field* is proved read by 0.13.0. An added event *kind*
is not: 0.13.0 and 0.14.x carry `kind` as a closed `EventKind` enum with no
`#[serde(other)]`, so a line of a kind added after them fails as an unknown variant.
Passing over an unknown kind entered the released `EventStream` in 0.15.0, and
`EventLines`, public only since 0.31.0, has done the same since then; both are proved
here for the pinned 0.32.2. A consumer on a release before 0.15.0 has to upgrade
before a producer writes a new kind.

Pin the version **exactly**. What is proved is a property of *that* build, and a
range that quietly moved would change what was proved without anyone deciding to.

It makes seven claims now, against four released builds, and each is the build the
claim is about:

- `tests/released.rs` holds **0.13.0** — a build from before an envelope carried
  `phase` — to reading the envelope this build stamps one on. It is linked as
  `onevcs-envelope-era`, because only a build that old can make that claim. The
  claim is about an added field and nothing more: its `EventKind` is closed, so its
  vocabulary bounds the kinds the journey feeds it.
- `tests/unknown_kind.rs` holds **0.32.2** to reading a stream this build wrote in
  which an envelope of a kind 0.32.2 has no word for — read from this build's
  `EventKind`, never spelled by the test — sits between two it knows: `EventLines`
  keeps the line and offers no envelope for it, its filtered read and `EventStream`
  leave it out, and each hands back exactly the known events.
- `tests/retired.rs` holds **0.32.2** — the release consumers ran when retirement
  landed (on 2026-09-26, the one `ai-orchestrator` pinned), so the build a consumer
  shared a host's `$ONEVCS_HOME` with — to reading the state this build leaves after
  retiring a branch: the registry, every session record, every stream (the
  `branch-superseded` and `branch-retired` kinds it has no word for included), and its
  own `recoverable` and `status` answers about a branch nothing retired, unchanged. It
  is the plain `onevcs` dependency. The version is a decision recorded here, not a
  mirror of any other repository's file: this project is offline and cannot read one,
  and the claim stays true of 0.32.2 whatever a consumer later pins. Moving it to a
  newer release is a new claim someone decides on, never a sync. It runs on every
  platform: `just check-quick`, which CI's `cross (windows-latest)` leg runs, reaches it
  through `onevcs-compat:test-quick`, so a landed branch is held to retiring on Windows too. Its
  `diagnosis` is what a failed retirement prints — the classification, whose `unknown`
  names the read that failed, and every read it makes asked again.
- `tests/verdicts.rs` holds both to a state root on which this build's
  finished-branches pass has recorded verdicts under `$ONEVCS_HOME/verdicts/`. The pass
  moves nothing an older build reads — the registry and every session record stay the
  bytes they were, at versions 7 and 3 — and **0.32.2** answers every read it makes
  (the registry, the session records, `recoverable`, `status`, every stream) exactly as
  before. **0.13.0 already refuses the base's registry**: it reads registry versions 2
  to 5 and parses a later one as version 5's shape, and version 6 dropped two fields
  that shape requires, so every verb of it that loads the registry fails on a host
  this build registered. That journey therefore holds it to something narrower and
  exact: every answer it gives — that refusal included — is byte-identical before and
  after the records are written. It runs on every platform, as `retired.rs` does.
- `tests/verified.rs` holds **0.40.1** — the last release cut before a publication
  recorded its verified boundary, so the build a host upgrading to this one shares its
  `$ONEVCS_HOME` with — to a state root on which this build left a real boundary under
  `$ONEVCS_HOME/verified/`: a `change-auto` publication verified and pushed its branch,
  opened its change request, and stopped on a red required check. The registry and
  every session record stay the bytes they were, at versions 6 and 3; 0.40.1 answers
  every read it makes (the registry, the session records, `recoverable`, `status`,
  every stream) exactly as it does with the record moved aside; and once the host's
  rerun is green it publishes the same branch through to the merge, leaving the record,
  the registry and the session records untouched. It is linked as `onevcs-previous`.
  The host is the e2e suite's own substituted `gh`, `crates/onevcs/tests/fixtures/gh`,
  included byte for byte — a boundary exists only once a change request is open, and
  that program is the host every hosted journey here publishes against. It is POSIX
  shell, so this journey is Unix-only, as every hosted e2e journey is.
- `tests/rules.rs` holds **all three** to reading a rules file that carries
  `base_merge:` and `checks:` — the amendment's own fixture in `docs/contract.md` —
  exactly as they read the same file without them: each release's `RulesFile` reads
  the two documents to equal values, and 0.32.2's and 0.40.1's `rules_check` answer a
  state root this build registered identically either way. That is the whole case for
  admitting both keys with no rules-file version bump, so it is proved against the
  builds already in the field rather than asserted.
- `tests/reopened.rs` holds **0.77.1** — the latest release, and one that knows the
  `change-reopened` kind — to reading the event a plain reopen of this build writes
  (head and base both present, so `restored_base` and `at` are `null`) as a reopen that
  restored no base: its `EventStream` reads the event whole, and its own
  `retarget_change` with `remove_restored_base` refuses rather than deleting the base,
  as this build's does. It is linked as `onevcs-reopen-era`, and its retarget is driven
  through `onevcs-testing` 0.23.17, the test host published beside it, over one host
  document this build's `onevcs-testing` (by path) wrote. **0.32.2** and **0.40.1**,
  from before the kind, are held to reading past it on both readers. **0.13.0** is
  outside the claim: its closed `EventKind` refuses every `change-reopened`, whatever
  its form, as it refuses any kind added after it.

The 0.32.2, 0.40.1 and 0.77.1 claims need this build to *write* what is read, so it
is linked too, from the path beside it, as `onevcs-current`: each journey writes with it and
reads back with the release, both through their libraries, in one process — which is
why each sets `ONEVCS_HOME` (and the retirement journey `HOME`) in its own process and
relies on nextest's process per test.

## Why it is not a workspace member, and why that must not change

Two packages named `onevcs` in one resolve graph make `--package onevcs`
ambiguous — and that spelling is on the release path:
`crates/onevcs/release/publish-crates.sh` runs `cargo pkgid --package onevcs` and `cargo publish
--package onevcs`, and `release.yml` builds every platform binary with it. None of
it would be caught here, because the publish journey stubs `cargo`; it would be
caught by a release that shipped nothing, which this repository has already had
twice. Moving this directory into `crates/` is therefore not a tidy-up.

The cost of being outside is exact and worth stating: `cargo deny` and `cargo
machete` are `--workspace`, so nothing here is licence-audited, advisory-audited,
or checked for unused dependencies. Its dependencies are four published builds of
this crate (0.77.1, 0.40.1, 0.32.2 and 0.13.0), this crate itself by path,
`onevcs-testing` twice — 0.23.17 from crates.io, which implements 0.77.1's interfaces,
and this tree's by path — `serde_json`, and `serde_yaml_ng` — the YAML reader every one
of those builds reads a rules file with, which `tests/rules.rs` hands the contract's
fixture to; adding another means saying so here. Five packages named `onevcs` resolve in
this graph — 0.77.1 twice while this crate is still at that version, once from crates.io
and once by path, which cargo keys apart by source —
which is harmless *here* — nothing runs `--package onevcs` against this manifest —
and is one more reason it stays out of the workspace next door.

## How it is run

It is the Nx project `onevcs-compat` (`compat/project.json`): its `test` and
`test-quick` run `just _compat-test`, and its `format-check` and `lint` hold it to the
crate's bar, so it is inside `just check` and `just gate` like everything else, and
`just bootstrap` fetches its committed lockfile. A project of its own because it is a
cargo project of its own, outside the workspace — not a second run of the workspace's
commands. Its inputs (`compatSource` in `nx.json`) are this directory and
`crates/onevcs/` and `crates/onevcs-testing/`, which it links by path (with the crates
those link), so a change to any of them re-runs it rather than replaying a cached pass. Its build lands in the clone's own `target` —
`.cargo/config.toml` reaches every crate under the clone — so there is no second
directory to clean. Because it links this crate by path, its lockfile records this
crate's version, and a release bump that release-plz makes leaves it stale; the
release job carries it along with `scripts/release-pr-carry.sh`, and `just
release-pr-check` proves a release PR's tree still bootstraps.
