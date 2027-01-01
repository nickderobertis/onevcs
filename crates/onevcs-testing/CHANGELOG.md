# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.23.26](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.23.25...onevcs-testing-v0.23.26) - 2027-01-01

### Performance

- *(history)* read recorded history once per process and answer branch questions in under a second ([#890](https://github.com/nickderobertis/onevcs/pull/890))

## [0.23.24](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.23.23...onevcs-testing-v0.23.24) - 2026-12-28

### Fixed

- *(testing)* settle a skipped draft check only by a run that can answer it ([#875](https://github.com/nickderobertis/onevcs/pull/875))

## [0.23.19](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.23.18...onevcs-testing-v0.23.19) - 2026-12-24

### Fixed

- *(publish)* keep one change request per head when its stack base moves, and settle path-filter skips ([#844](https://github.com/nickderobertis/onevcs/pull/844))

## [0.23.9](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.23.8...onevcs-testing-v0.23.9) - 2026-12-16

### Added

- reconcile merged changes and screen immutable publication heads ([#801](https://github.com/nickderobertis/onevcs/pull/801))

## [0.23.4](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.23.3...onevcs-testing-v0.23.4) - 2026-12-11

### Added

- *(session)* [**breaking**] open sealed sessions under a caller's root and hand their branch back only on release ([#753](https://github.com/nickderobertis/onevcs/pull/753))
- *(session)* [**breaking**] reopen a session where an earlier one worked, and close a change request deleting its branch ([#728](https://github.com/nickderobertis/onevcs/pull/728))
- [**breaking**] answer host-wide recovery reads in under a second, never overflowing git's argument list ([#652](https://github.com/nickderobertis/onevcs/pull/652))
- *(change)* upsert keyed standing comments without a session ([#620](https://github.com/nickderobertis/onevcs/pull/620))
- *(export)* [**breaking**] carry every file across an export, binary and Git LFS included ([#608](https://github.com/nickderobertis/onevcs/pull/608))
- record failing optional checks as attention, follow late checks and read release holdups ([#598](https://github.com/nickderobertis/onevcs/pull/598))
- [**breaking**] expose invocation-scoped landing events and significance ([#403](https://github.com/nickderobertis/onevcs/pull/403))
- *(publish)* keep watching a draft while work on its head still runs, before and after an early lift ([#374](https://github.com/nickderobertis/onevcs/pull/374))
- *(session)* [**breaking**] merge a moved base on conflict and arm timed-out changes ([#372](https://github.com/nickderobertis/onevcs/pull/372))
- *(change)* read where change requests stand and retarget one to another base ([#364](https://github.com/nickderobertis/onevcs/pull/364))
- *(change)* read a change request's review comments and reply in their threads ([#360](https://github.com/nickderobertis/onevcs/pull/360))
- implement visibility, neutral exports and publication checks ([#347](https://github.com/nickderobertis/onevcs/pull/347))
- *(recoverable)* answer decision reads cheaply and retain preserved session labels ([#332](https://github.com/nickderobertis/onevcs/pull/332))
- *(events)* record each gate run and each landing time a publication makes ([#313](https://github.com/nickderobertis/onevcs/pull/313))
- *(publish-branch)* [**breaking**] hold a branch for the whole of its out-of-band publication ([#292](https://github.com/nickderobertis/onevcs/pull/292))
- *(publish)* [**breaking**] end the merge watch on a known conflict or a cancel ([#284](https://github.com/nickderobertis/onevcs/pull/284))
- *(session)* [**breaking**] leave a continued branch's conflicting merge for the worker to resolve ([#269](https://github.com/nickderobertis/onevcs/pull/269))
- *(publish)* [**breaking**] open every change request as a draft and lift or keep it by policy once its checks settle ([#259](https://github.com/nickderobertis/onevcs/pull/259))
- *(branches)* retire branches that provably hold no work, and reclaim superseded ones ([#241](https://github.com/nickderobertis/onevcs/pull/241))
- *(session)* take a caller's branch name to cut, and a configured prefix for every branch ([#226](https://github.com/nickderobertis/onevcs/pull/226))
- *(event)* [**breaking**] own the event vocabulary and Phase, off the bus agent crate ([#205](https://github.com/nickderobertis/onevcs/pull/205))
- *(session)* label session records and filter listings by label or token, and make recoverable cheap ([#190](https://github.com/nickderobertis/onevcs/pull/190))
- *(preserve)* push an unpublished branch to its origin without publishing it ([#186](https://github.com/nickderobertis/onevcs/pull/186))
- *(session)* pool warm worktree slots per identity, lazily, returned rather than removed ([#167](https://github.com/nickderobertis/onevcs/pull/167))
- *(publish)* let a session open its change request as a draft, describe it, and mark it ready ([#138](https://github.com/nickderobertis/onevcs/pull/138))
- *(identity)* gate and report on the publication policy that is configured ([#136](https://github.com/nickderobertis/onevcs/pull/136))
- publish a change request as a draft carrying the reason it is not ready ([#119](https://github.com/nickderobertis/onevcs/pull/119))
- *(events)* correlate release phases and retried sessions ([#80](https://github.com/nickderobertis/onevcs/pull/80))
- *(rules)* [**breaking**] make the repository's own merge path the only verifier ([#65](https://github.com/nickderobertis/onevcs/pull/65))
- *(publish)* evidence every publication failure, and watch an auto-merge to its end ([#63](https://github.com/nickderobertis/onevcs/pull/63))
- *(status)* [**breaking**] decide landing from history, and never resume a landed branch ([#61](https://github.com/nickderobertis/onevcs/pull/61))
- *(session)* continue a pinned branch that already exists ([#57](https://github.com/nickderobertis/onevcs/pull/57))
- *(publish)* replay a stacked branch, and lease the push it rewrote ([#43](https://github.com/nickderobertis/onevcs/pull/43))
- open a change request with the caller's own body ([#40](https://github.com/nickderobertis/onevcs/pull/40))
- report which live sessions hold a repository identity ([#16](https://github.com/nickderobertis/onevcs/pull/16))
- serve publish, close, and events through the provider seam ([#11](https://github.com/nickderobertis/onevcs/pull/11))
- [**breaking**] version the file-backed state and check its bytes in ([#9](https://github.com/nickderobertis/onevcs/pull/9))

### Changed

- *(event)* take the wire envelope, the filter grammar, the stream emitter and redaction from onemessagebus ([#148](https://github.com/nickderobertis/onevcs/pull/148))

### Fixed

- answer a warm host-wide recovery read without re-deriving unchanged branches ([#667](https://github.com/nickderobertis/onevcs/pull/667))
- *(status)* report a draft held for review as held for review ([#641](https://github.com/nickderobertis/onevcs/pull/641))
- *(publish)* settle required checks before taking the merge turn ([#592](https://github.com/nickderobertis/onevcs/pull/592))
- *(progress)* relay a remote landing only once the host reports it ([#454](https://github.com/nickderobertis/onevcs/pull/454))
- *(boundary)* narrow conventional test and tooling package names ([#407](https://github.com/nickderobertis/onevcs/pull/407))
- *(retire)* [**breaking**] retire a branch as merged only on its own repository's change request merged at its head ([#381](https://github.com/nickderobertis/onevcs/pull/381))
- *(publish)* count a required context with no run as pending before calling checks settled ([#339](https://github.com/nickderobertis/onevcs/pull/339))
- *(retire)* retire landed branches on Windows and name an unknown read ([#290](https://github.com/nickderobertis/onevcs/pull/290))
- *(publish)* keep closing lines in a squash, backfill a late landing, and name a host-prerequisite refusal ([#163](https://github.com/nickderobertis/onevcs/pull/163))
- bind a merge-path verdict to the commit the publication just pushed ([#84](https://github.com/nickderobertis/onevcs/pull/84))
- find preserved work and refuse a pin you cannot honour ([#38](https://github.com/nickderobertis/onevcs/pull/38))
- *(publish)* refuse an empty-diff PR; raise the title limit to 120 ([#30](https://github.com/nickderobertis/onevcs/pull/30))
- read check state through an API a fine-grained token can reach ([#15](https://github.com/nickderobertis/onevcs/pull/15))

### Performance

- *(session)* answer a repository holder read from one shared proof pass ([#707](https://github.com/nickderobertis/onevcs/pull/707))
- answer a warm host-wide recovery read in under a second ([#680](https://github.com/nickderobertis/onevcs/pull/680))
- *(host)* skip host reads a caller already answered when opening sessions, replying and republishing ([#434](https://github.com/nickderobertis/onevcs/pull/434))

## [0.23.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.22.3...onevcs-testing-v0.23.0) - 2026-12-08

### Added

- *(session)* [**breaking**] open sealed sessions under a caller's root and hand their branch back only on release ([#753](https://github.com/nickderobertis/onevcs/pull/753))

## [0.22.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.21.12...onevcs-testing-v0.22.0) - 2026-11-30

### Added

- *(session)* [**breaking**] reopen a session where an earlier one worked, and close a change request deleting its branch ([#728](https://github.com/nickderobertis/onevcs/pull/728))

## [0.21.10](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.21.9...onevcs-testing-v0.21.10) - 2026-11-24

### Performance

- *(session)* answer a repository holder read from one shared proof pass ([#707](https://github.com/nickderobertis/onevcs/pull/707))

## [0.21.6](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.21.5...onevcs-testing-v0.21.6) - 2026-11-15

### Performance

- answer a warm host-wide recovery read in under a second ([#680](https://github.com/nickderobertis/onevcs/pull/680))

## [0.21.3](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.21.2...onevcs-testing-v0.21.3) - 2026-11-12

### Fixed

- answer a warm host-wide recovery read without re-deriving unchanged branches ([#667](https://github.com/nickderobertis/onevcs/pull/667))

## [0.21.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.20.5...onevcs-testing-v0.21.0) - 2026-11-09

### Added

- [**breaking**] answer host-wide recovery reads in under a second, never overflowing git's argument list ([#652](https://github.com/nickderobertis/onevcs/pull/652))

## [0.20.4](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.20.3...onevcs-testing-v0.20.4) - 2026-11-08

### Fixed

- *(status)* report a draft held for review as held for review ([#641](https://github.com/nickderobertis/onevcs/pull/641))

## [0.20.1](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.20.0...onevcs-testing-v0.20.1) - 2026-11-05

### Added

- *(change)* upsert keyed standing comments without a session ([#620](https://github.com/nickderobertis/onevcs/pull/620))

## [0.20.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.31...onevcs-testing-v0.20.0) - 2026-11-04

### Added

- *(export)* [**breaking**] carry every file across an export, binary and Git LFS included ([#608](https://github.com/nickderobertis/onevcs/pull/608))

## [0.19.29](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.28...onevcs-testing-v0.19.29) - 2026-11-02

### Added

- record failing optional checks as attention, follow late checks and read release holdups ([#598](https://github.com/nickderobertis/onevcs/pull/598))

## [0.19.28](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.27...onevcs-testing-v0.19.28) - 2026-11-01

### Fixed

- *(publish)* settle required checks before taking the merge turn ([#592](https://github.com/nickderobertis/onevcs/pull/592))

## [0.19.6](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.5...onevcs-testing-v0.19.6) - 2026-10-18

### Fixed

- *(progress)* relay a remote landing only once the host reports it ([#454](https://github.com/nickderobertis/onevcs/pull/454))

## [0.19.4](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.3...onevcs-testing-v0.19.4) - 2026-10-16

### Performance

- *(host)* skip host reads a caller already answered when opening sessions, replying and republishing ([#434](https://github.com/nickderobertis/onevcs/pull/434))

## [0.19.2](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.19.1...onevcs-testing-v0.19.2) - 2026-10-14

### Fixed

- *(boundary)* narrow conventional test and tooling package names ([#407](https://github.com/nickderobertis/onevcs/pull/407))

## [0.19.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.18.2...onevcs-testing-v0.19.0) - 2026-10-13

### Added

- [**breaking**] expose invocation-scoped landing events and significance ([#403](https://github.com/nickderobertis/onevcs/pull/403))

## [0.18.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.17.0...onevcs-testing-v0.18.0) - 2026-10-12

### Fixed

- *(retire)* [**breaking**] retire a branch as merged only on its own repository's change request merged at its head ([#381](https://github.com/nickderobertis/onevcs/pull/381))

## [0.17.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.16.0...onevcs-testing-v0.17.0) - 2026-10-12

### Added

- *(publish)* keep watching a draft while work on its head still runs, before and after an early lift ([#374](https://github.com/nickderobertis/onevcs/pull/374))

## [0.16.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.15.0...onevcs-testing-v0.16.0) - 2026-10-11

### Added

- *(session)* [**breaking**] merge a moved base on conflict and arm timed-out changes ([#372](https://github.com/nickderobertis/onevcs/pull/372))

## [0.15.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.14.0...onevcs-testing-v0.15.0) - 2026-10-11

### Added

- *(change)* read where change requests stand and retarget one to another base ([#364](https://github.com/nickderobertis/onevcs/pull/364))

## [0.14.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.13.7...onevcs-testing-v0.14.0) - 2026-10-11

### Added

- *(change)* read a change request's review comments and reply in their threads ([#360](https://github.com/nickderobertis/onevcs/pull/360))

## [0.13.5](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.13.4...onevcs-testing-v0.13.5) - 2026-10-09

### Added

- implement visibility, neutral exports and publication checks ([#347](https://github.com/nickderobertis/onevcs/pull/347))

## [0.13.3](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.13.2...onevcs-testing-v0.13.3) - 2026-10-09

### Added

- *(recoverable)* answer decision reads cheaply and retain preserved session labels ([#332](https://github.com/nickderobertis/onevcs/pull/332))

### Fixed

- *(publish)* count a required context with no run as pending before calling checks settled ([#339](https://github.com/nickderobertis/onevcs/pull/339))

## [0.13.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.12.4...onevcs-testing-v0.13.0) - 2026-10-05

### Added

- *(events)* record each gate run and each landing time a publication makes ([#313](https://github.com/nickderobertis/onevcs/pull/313))

## [0.12.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.11.1...onevcs-testing-v0.12.0) - 2026-10-03

### Added

- *(publish-branch)* [**breaking**] hold a branch for the whole of its out-of-band publication ([#292](https://github.com/nickderobertis/onevcs/pull/292))

## [0.11.1](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.11.0...onevcs-testing-v0.11.1) - 2026-10-03

### Fixed

- *(retire)* retire landed branches on Windows and name an unknown read ([#290](https://github.com/nickderobertis/onevcs/pull/290))

## [0.11.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.10.0...onevcs-testing-v0.11.0) - 2026-10-03

### Added

- *(publish)* [**breaking**] end the merge watch on a known conflict or a cancel ([#284](https://github.com/nickderobertis/onevcs/pull/284))

## [0.10.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.9.0...onevcs-testing-v0.10.0) - 2026-10-01

### Added

- *(session)* [**breaking**] leave a continued branch's conflicting merge for the worker to resolve ([#269](https://github.com/nickderobertis/onevcs/pull/269))

## [0.9.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.8.6...onevcs-testing-v0.9.0) - 2026-09-30

### Added

- *(publish)* [**breaking**] open every change request as a draft and lift or keep it by policy once its checks settle ([#259](https://github.com/nickderobertis/onevcs/pull/259))

## [0.8.4](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.8.3...onevcs-testing-v0.8.4) - 2026-09-26

### Added

- *(branches)* retire branches that provably hold no work, and reclaim superseded ones ([#241](https://github.com/nickderobertis/onevcs/pull/241))

## [0.8.3](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.8.2...onevcs-testing-v0.8.3) - 2026-09-26

### Added

- *(session)* take a caller's branch name to cut, and a configured prefix for every branch ([#226](https://github.com/nickderobertis/onevcs/pull/226))

## [0.8.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.7.5...onevcs-testing-v0.8.0) - 2026-09-23

### Added

- *(event)* [**breaking**] own the event vocabulary and Phase, off the bus agent crate ([#205](https://github.com/nickderobertis/onevcs/pull/205))

## [0.7.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.6.11...onevcs-testing-v0.7.0) - 2026-09-21

### Added

- *(session)* label session records and filter listings by label or token, and make recoverable cheap ([#190](https://github.com/nickderobertis/onevcs/pull/190))

## [0.6.10](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.6.9...onevcs-testing-v0.6.10) - 2026-09-21

### Added

- *(preserve)* push an unpublished branch to its origin without publishing it ([#186](https://github.com/nickderobertis/onevcs/pull/186))

## [0.6.7](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.6.6...onevcs-testing-v0.6.7) - 2026-09-19

### Added

- *(session)* pool warm worktree slots per identity, lazily, returned rather than removed ([#167](https://github.com/nickderobertis/onevcs/pull/167))

## [0.6.6](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.6.5...onevcs-testing-v0.6.6) - 2026-09-18

### Fixed

- *(publish)* keep closing lines in a squash, backfill a late landing, and name a host-prerequisite refusal ([#163](https://github.com/nickderobertis/onevcs/pull/163))

## [0.6.3](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.6.2...onevcs-testing-v0.6.3) - 2026-09-14

### Changed

- *(event)* take the wire envelope, the filter grammar, the stream emitter and redaction from onemessagebus ([#148](https://github.com/nickderobertis/onevcs/pull/148))

## [0.6.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.5.7...onevcs-testing-v0.6.0) - 2026-09-11

### Added

- *(publish)* let a session open its change request as a draft, describe it, and mark it ready ([#138](https://github.com/nickderobertis/onevcs/pull/138))

## [0.5.7](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.5.6...onevcs-testing-v0.5.7) - 2026-09-11

### Added

- *(identity)* gate and report on the publication policy that is configured ([#136](https://github.com/nickderobertis/onevcs/pull/136))

## [0.5.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.4.23...onevcs-testing-v0.5.0) - 2026-08-30

### Added

- publish a change request as a draft carrying the reason it is not ready ([#119](https://github.com/nickderobertis/onevcs/pull/119))

## [0.4.9](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.4.8...onevcs-testing-v0.4.9) - 2026-08-25

### Fixed

- bind a merge-path verdict to the commit the publication just pushed ([#84](https://github.com/nickderobertis/onevcs/pull/84))

## [0.4.7](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.4.6...onevcs-testing-v0.4.7) - 2026-08-24

### Added

- *(events)* correlate release phases and retried sessions ([#80](https://github.com/nickderobertis/onevcs/pull/80))

## [0.4.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.3.1...onevcs-testing-v0.4.0) - 2026-08-21

### Added

- *(rules)* [**breaking**] make the repository's own merge path the only verifier ([#65](https://github.com/nickderobertis/onevcs/pull/65))

## [0.3.1](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.3.0...onevcs-testing-v0.3.1) - 2026-08-21

### Added

- *(publish)* evidence every publication failure, and watch an auto-merge to its end ([#63](https://github.com/nickderobertis/onevcs/pull/63))

## [0.3.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.2.8...onevcs-testing-v0.3.0) - 2026-08-20

### Added

- *(status)* [**breaking**] decide landing from history, and never resume a landed branch ([#61](https://github.com/nickderobertis/onevcs/pull/61))

## [0.2.7](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.2.6...onevcs-testing-v0.2.7) - 2026-08-20

### Added

- *(session)* continue a pinned branch that already exists ([#57](https://github.com/nickderobertis/onevcs/pull/57))

## [0.2.1](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.2.0...onevcs-testing-v0.2.1) - 2026-08-16

### Added

- *(publish)* replay a stacked branch, and lease the push it rewrote ([#43](https://github.com/nickderobertis/onevcs/pull/43))

## [0.2.0](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.12...onevcs-testing-v0.2.0) - 2026-08-16

### Added

- open a change request with the caller's own body ([#40](https://github.com/nickderobertis/onevcs/pull/40))

## [0.1.12](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.11...onevcs-testing-v0.1.12) - 2026-08-16

### Fixed

- find preserved work and refuse a pin you cannot honour ([#38](https://github.com/nickderobertis/onevcs/pull/38))

## [0.1.8](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.7...onevcs-testing-v0.1.8) - 2026-08-15

### Fixed

- *(publish)* refuse an empty-diff PR; raise the title limit to 120 ([#30](https://github.com/nickderobertis/onevcs/pull/30))

## [0.1.3](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.2...onevcs-testing-v0.1.3) - 2026-08-12

### Added

- report which live sessions hold a repository identity ([#16](https://github.com/nickderobertis/onevcs/pull/16))

## [0.1.2](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.1...onevcs-testing-v0.1.2) - 2026-08-12

### Fixed

- read check state through an API a fine-grained token can reach ([#15](https://github.com/nickderobertis/onevcs/pull/15))

## [0.1.1](https://github.com/nickderobertis/onevcs/compare/onevcs-testing-v0.1.0...onevcs-testing-v0.1.1) - 2026-08-11

### Added

- serve publish, close, and events through the provider seam ([#11](https://github.com/nickderobertis/onevcs/pull/11))

## [0.1.0](https://github.com/nickderobertis/onevcs/releases/tag/onevcs-testing-v0.1.0) - 2026-08-10

### Added

- [**breaking**] version the file-backed state and check its bytes in ([#9](https://github.com/nickderobertis/onevcs/pull/9))
