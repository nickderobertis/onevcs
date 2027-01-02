# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.81.2](https://github.com/nickderobertis/onevcs/compare/v0.81.1...v0.81.2) - 2027-01-02

### Performance

- *(sessions)* name the sessions holding several repositories from one reading of the host ([#895](https://github.com/nickderobertis/onevcs/pull/895))

## [0.81.1](https://github.com/nickderobertis/onevcs/compare/v0.81.0...v0.81.1) - 2027-01-01

### Performance

- *(history)* read recorded history once per process and answer branch questions in under a second ([#890](https://github.com/nickderobertis/onevcs/pull/890))

## [0.81.0](https://github.com/nickderobertis/onevcs/compare/v0.80.2...v0.81.0) - 2027-01-01

### Added

- *(boundary)* answer about many repositories in one question, and keep GitHub's visibility answer for a day ([#889](https://github.com/nickderobertis/onevcs/pull/889))

## [0.80.2](https://github.com/nickderobertis/onevcs/compare/v0.80.1...v0.80.2) - 2026-12-28

### Fixed

- *(publish)* keep the checks a lifted draft waits for when a publication is resumed ([#879](https://github.com/nickderobertis/onevcs/pull/879))

## [0.80.1](https://github.com/nickderobertis/onevcs/compare/v0.80.0...v0.80.1) - 2026-12-27

### Fixed

- *(preserve)* let a released retry be preserved past earlier held sealed attempts ([#874](https://github.com/nickderobertis/onevcs/pull/874))

## [0.80.0](https://github.com/nickderobertis/onevcs/compare/v0.79.1...v0.80.0) - 2026-12-26

### Added

- *(link)* [**breaking**] build web links to files, commits, comparisons and changes from recorded facts ([#869](https://github.com/nickderobertis/onevcs/pull/869))

## [0.79.1](https://github.com/nickderobertis/onevcs/compare/v0.79.0...v0.79.1) - 2026-12-26

### Added

- *(history)* read what a commit changed as a unified diff ([#868](https://github.com/nickderobertis/onevcs/pull/868))

## [0.79.0](https://github.com/nickderobertis/onevcs/compare/v0.78.1...v0.79.0) - 2026-12-25

### Added

- *(branch)* push a rewritten history of a non-base branch under a lease ([#856](https://github.com/nickderobertis/onevcs/pull/856))

## [0.78.1](https://github.com/nickderobertis/onevcs/compare/v0.78.0...v0.78.1) - 2026-12-24

### Fixed

- *(publish)* keep one change request per head when its stack base moves, and settle path-filter skips ([#844](https://github.com/nickderobertis/onevcs/pull/844))
- *(workspace)* clear untracked nested repositories from returned slots and refuse preserving undeclared submodules ([#846](https://github.com/nickderobertis/onevcs/pull/846))
- *(usage)* run the real gh when the shim's recorder is gone, and charge nothing for authenticated 304 replies ([#843](https://github.com/nickderobertis/onevcs/pull/843))

## [0.78.0](https://github.com/nickderobertis/onevcs/compare/v0.77.1...v0.78.0) - 2026-12-23

### Added

- *(history)* fetch a change request's history, and read a worktree's root, files and shallow remedy ([#842](https://github.com/nickderobertis/onevcs/pull/842))
- *(change)* [**breaking**] reopen a closed change whose base still exists without restoring the base ([#841](https://github.com/nickderobertis/onevcs/pull/841))

## [0.77.1](https://github.com/nickderobertis/onevcs/compare/v0.77.0...v0.77.1) - 2026-12-22

### Added

- *(history)* read a checkout's origin, head, branch and cleanliness without the registry ([#829](https://github.com/nickderobertis/onevcs/pull/829))

## [0.77.0](https://github.com/nickderobertis/onevcs/compare/v0.76.2...v0.77.0) - 2026-12-21

### Added

- *(host)* list a repository's named artifacts and a branch's commits with dates, authors and links ([#822](https://github.com/nickderobertis/onevcs/pull/822))

## [0.76.2](https://github.com/nickderobertis/onevcs/compare/v0.76.1...v0.76.2) - 2026-12-20

### Fixed

- *(recovery)* drop cached recovery answers once their base or branch has moved on ([#817](https://github.com/nickderobertis/onevcs/pull/817))

## [0.76.1](https://github.com/nickderobertis/onevcs/compare/v0.76.0...v0.76.1) - 2026-12-20

### Added

- *(usage)* add the github-usage action that keeps each CI job's GitHub calls with that job ([#814](https://github.com/nickderobertis/onevcs/pull/814))

## [0.76.0](https://github.com/nickderobertis/onevcs/compare/v0.75.0...v0.76.0) - 2026-12-20

### Added

- *(usage)* keep each machine's usage store to 30 days of raw records, compacted by its own recording processes ([#812](https://github.com/nickderobertis/onevcs/pull/812))

## [0.75.0](https://github.com/nickderobertis/onevcs/compare/v0.74.0...v0.75.0) - 2026-12-19

### Added

- *(usage)* record every GitHub request onevcs's gh and the gh shim make ([#809](https://github.com/nickderobertis/onevcs/pull/809))

## [0.74.0](https://github.com/nickderobertis/onevcs/compare/v0.73.9...v0.74.0) - 2026-12-19

### Added

- *(usage)* report where the account's GitHub quota went, per quota owner, from local and CI records ([#807](https://github.com/nickderobertis/onevcs/pull/807))

## [0.73.9](https://github.com/nickderobertis/onevcs/compare/v0.73.8...v0.73.9) - 2026-12-18

### Added

- *(usage)* add the onevcs-usage crate, the one record every GitHub usage writer and reader shares ([#805](https://github.com/nickderobertis/onevcs/pull/805))

## [0.73.8](https://github.com/nickderobertis/onevcs/compare/v0.73.7...v0.73.8) - 2026-12-16

### Added

- reconcile merged changes and screen immutable publication heads ([#801](https://github.com/nickderobertis/onevcs/pull/801))

## [0.73.7](https://github.com/nickderobertis/onevcs/compare/v0.73.6...v0.73.7) - 2026-12-13

### Fixed

- *(boundary)* read a private repository's submodule workspaces from the commit the submodule records ([#795](https://github.com/nickderobertis/onevcs/pull/795))

## [0.73.6](https://github.com/nickderobertis/onevcs/compare/v0.73.5...v0.73.6) - 2026-12-12

### Fixed

- *(publish)* answer no branch without starting git when a session's directory is gone ([#782](https://github.com/nickderobertis/onevcs/pull/782))

## [0.73.5](https://github.com/nickderobertis/onevcs/compare/v0.73.4...v0.73.5) - 2026-12-12

### Fixed

- *(publish)* read each check execution apart from others sharing its name, and download its log once ([#778](https://github.com/nickderobertis/onevcs/pull/778))

## [0.73.4](https://github.com/nickderobertis/onevcs/compare/v0.73.3...v0.73.4) - 2026-12-11

### Added

- *(link)* link a worktree file to the GitHub permalink holding its exact bytes ([#777](https://github.com/nickderobertis/onevcs/pull/777))

## [0.73.3](https://github.com/nickderobertis/onevcs/compare/v0.73.2...v0.73.3) - 2026-12-11

### Fixed

- *(session)* refuse to close an occupied sealed session on Windows and prove sealed sessions there ([#770](https://github.com/nickderobertis/onevcs/pull/770))

## [0.73.2](https://github.com/nickderobertis/onevcs/compare/v0.73.1...v0.73.2) - 2026-12-10

### Fixed

- *(boundary)* answer a GitHub repository's visibility through GraphQL when its REST read goes unanswered ([#767](https://github.com/nickderobertis/onevcs/pull/767))

## [0.73.1](https://github.com/nickderobertis/onevcs/compare/v0.73.0...v0.73.1) - 2026-12-10

### Added

- *(history)* read commits, changes and throwaway snapshots of any local git repository ([#762](https://github.com/nickderobertis/onevcs/pull/762))

## [0.73.0](https://github.com/nickderobertis/onevcs/compare/v0.72.0...v0.73.0) - 2026-12-08

### Added

- skip settled retirement reads and observe remote invocations ([#756](https://github.com/nickderobertis/onevcs/pull/756))

## [0.72.0](https://github.com/nickderobertis/onevcs/compare/v0.71.2...v0.72.0) - 2026-12-08

### Added

- *(session)* [**breaking**] open sealed sessions under a caller's root and hand their branch back only on release ([#753](https://github.com/nickderobertis/onevcs/pull/753))

## [0.71.2](https://github.com/nickderobertis/onevcs/compare/v0.71.1...v0.71.2) - 2026-12-04

### Fixed

- *(host)* read whether a repository allows auto-merge through the GraphQL API gh supports ([#743](https://github.com/nickderobertis/onevcs/pull/743))

## [0.71.1](https://github.com/nickderobertis/onevcs/compare/v0.71.0...v0.71.1) - 2026-12-03

### Fixed

- *(standings)* read check rollups through the pull request's last commit so fork pull requests stay readable ([#737](https://github.com/nickderobertis/onevcs/pull/737))

## [0.71.0](https://github.com/nickderobertis/onevcs/compare/v0.70.0...v0.71.0) - 2026-12-03

### Fixed

- *(host-query)* [**breaking**] carry the requests a failed host query already spent ([#734](https://github.com/nickderobertis/onevcs/pull/734))

## [0.70.0](https://github.com/nickderobertis/onevcs/compare/v0.69.2...v0.70.0) - 2026-11-30

### Added

- *(session)* [**breaking**] reopen a session where an earlier one worked, and close a change request deleting its branch ([#728](https://github.com/nickderobertis/onevcs/pull/728))

## [0.69.2](https://github.com/nickderobertis/onevcs/compare/v0.69.1...v0.69.2) - 2026-11-27

### Performance

- *(git)* keep git answers on ReFS volumes, whose file ids take 128 bits ([#718](https://github.com/nickderobertis/onevcs/pull/718))

## [0.69.1](https://github.com/nickderobertis/onevcs/compare/v0.69.0...v0.69.1) - 2026-11-25

### Performance

- *(git)* start fewer git processes for the reads onepipeline's engine repeats most ([#712](https://github.com/nickderobertis/onevcs/pull/712))

## [0.69.0](https://github.com/nickderobertis/onevcs/compare/v0.68.0...v0.69.0) - 2026-11-24

### Fixed

- *(publish)* wait out a host rate limit on the merge-path read and name the landing verb the branch takes ([#708](https://github.com/nickderobertis/onevcs/pull/708))

### Performance

- *(session)* answer a repository holder read from one shared proof pass ([#707](https://github.com/nickderobertis/onevcs/pull/707))

## [0.68.0](https://github.com/nickderobertis/onevcs/compare/v0.67.3...v0.68.0) - 2026-11-19

### Added

- *(adoption)* [**breaking**] refuse a release wait on an artifact the consumer's declared installs do not hold ([#702](https://github.com/nickderobertis/onevcs/pull/702))

## [0.67.3](https://github.com/nickderobertis/onevcs/compare/v0.67.2...v0.67.3) - 2026-11-16

### Performance

- *(git)* answer the engine's repeated repository reads without a git process each ([#696](https://github.com/nickderobertis/onevcs/pull/696))

## [0.67.2](https://github.com/nickderobertis/onevcs/compare/v0.67.1...v0.67.2) - 2026-11-16

### Fixed

- keep an operator's own GIT_OPTIONAL_LOCKS on onevcs's status reads ([#685](https://github.com/nickderobertis/onevcs/pull/685))

## [0.67.1](https://github.com/nickderobertis/onevcs/compare/v0.67.0...v0.67.1) - 2026-11-15

### Performance

- answer a warm host-wide recovery read in under a second ([#680](https://github.com/nickderobertis/onevcs/pull/680))

## [0.67.0](https://github.com/nickderobertis/onevcs/compare/v0.66.0...v0.67.0) - 2026-11-13

### Added

- *(rules)* [**breaking**] resolve a repository's default publication policy from its onevcs.toml ([#675](https://github.com/nickderobertis/onevcs/pull/675))

## [0.66.0](https://github.com/nickderobertis/onevcs/compare/v0.65.2...v0.66.0) - 2026-11-12

### Fixed

- [**breaking**] stop refusing release adoptions that onepipeline completes ([#670](https://github.com/nickderobertis/onevcs/pull/670))

## [0.65.2](https://github.com/nickderobertis/onevcs/compare/v0.65.1...v0.65.2) - 2026-11-12

### Fixed

- answer a warm host-wide recovery read without re-deriving unchanged branches ([#667](https://github.com/nickderobertis/onevcs/pull/667))

## [0.65.1](https://github.com/nickderobertis/onevcs/compare/v0.65.0...v0.65.1) - 2026-11-11

### Fixed

- a fetch survives a concurrent update of the refs it writes ([#664](https://github.com/nickderobertis/onevcs/pull/664))

## [0.65.0](https://github.com/nickderobertis/onevcs/compare/v0.64.0...v0.65.0) - 2026-11-10

### Added

- answer whether a consumer's release adoption of a producer can complete ([#658](https://github.com/nickderobertis/onevcs/pull/658))

### Fixed

- *(deps)* [**breaking**] build on onemessagebus 0.11 ([#657](https://github.com/nickderobertis/onevcs/pull/657))

## [0.64.0](https://github.com/nickderobertis/onevcs/compare/v0.63.0...v0.64.0) - 2026-11-09

### Added

- [**breaking**] answer host-wide recovery reads in under a second, never overflowing git's argument list ([#652](https://github.com/nickderobertis/onevcs/pull/652))

### Fixed

- *(recoverable)* stop listing branches onevcs itself published ([#643](https://github.com/nickderobertis/onevcs/pull/643))

## [0.63.0](https://github.com/nickderobertis/onevcs/compare/v0.62.1...v0.63.0) - 2026-11-08

### Fixed

- *(deps)* [**breaking**] build on onemessagebus 0.10 ([#648](https://github.com/nickderobertis/onevcs/pull/648))

## [0.62.1](https://github.com/nickderobertis/onevcs/compare/v0.62.0...v0.62.1) - 2026-11-08

### Fixed

- *(status)* report a draft held for review as held for review ([#641](https://github.com/nickderobertis/onevcs/pull/641))

## [0.62.0](https://github.com/nickderobertis/onevcs/compare/v0.61.1...v0.62.0) - 2026-11-08

### Added

- *(session)* record post-checkout provisioning as a session event and never fail an open on it ([#642](https://github.com/nickderobertis/onevcs/pull/642))

## [0.61.1](https://github.com/nickderobertis/onevcs/compare/v0.61.0...v0.61.1) - 2026-11-06

### Fixed

- *(change)* find a standing comment the GitHub Actions bot wrote ([#624](https://github.com/nickderobertis/onevcs/pull/624))

## [0.61.0](https://github.com/nickderobertis/onevcs/compare/v0.60.0...v0.61.0) - 2026-11-05

### Added

- *(change)* upsert keyed standing comments without a session ([#620](https://github.com/nickderobertis/onevcs/pull/620))

## [0.60.0](https://github.com/nickderobertis/onevcs/compare/v0.59.1...v0.60.0) - 2026-11-04

### Added

- *(export)* [**breaking**] carry every file across an export, binary and Git LFS included ([#608](https://github.com/nickderobertis/onevcs/pull/608))

## [0.59.1](https://github.com/nickderobertis/onevcs/compare/v0.59.0...v0.59.1) - 2026-11-03

### Fixed

- push an unmoved change once instead of resyncing it after its checks settle ([#605](https://github.com/nickderobertis/onevcs/pull/605))

## [0.59.0](https://github.com/nickderobertis/onevcs/compare/v0.58.0...v0.59.0) - 2026-11-03

### Added

- *(boundary)* [**breaking**] replace declared private terms through the privateterms crate and sanitize public output ([#602](https://github.com/nickderobertis/onevcs/pull/602))

## [0.58.0](https://github.com/nickderobertis/onevcs/compare/v0.57.6...v0.58.0) - 2026-11-02

### Added

- record failing optional checks as attention, follow late checks and read release holdups ([#598](https://github.com/nickderobertis/onevcs/pull/598))

## [0.57.6](https://github.com/nickderobertis/onevcs/compare/v0.57.5...v0.57.6) - 2026-11-01

### Fixed

- *(publish)* settle required checks before taking the merge turn ([#592](https://github.com/nickderobertis/onevcs/pull/592))

## [0.57.5](https://github.com/nickderobertis/onevcs/compare/v0.57.4...v0.57.5) - 2026-11-01

### Fixed

- *(config)* read valueless git config entries without panicking ([#590](https://github.com/nickderobertis/onevcs/pull/590))

## [0.57.4](https://github.com/nickderobertis/onevcs/compare/v0.57.3...v0.57.4) - 2026-10-29

### Fixed

- *(boundary)* never refuse a removal at the public boundary check ([#579](https://github.com/nickderobertis/onevcs/pull/579))

## [0.57.3](https://github.com/nickderobertis/onevcs/compare/v0.57.2...v0.57.3) - 2026-10-29

### Performance

- *(recoverable)* bring the warm recoverable-decision latency back under 0.3 s ([#576](https://github.com/nickderobertis/onevcs/pull/576))

## [0.57.2](https://github.com/nickderobertis/onevcs/compare/v0.57.1...v0.57.2) - 2026-10-29

### Fixed

- *(publish)* check publication checkout readiness once the publication holds its turn ([#570](https://github.com/nickderobertis/onevcs/pull/570))

## [0.57.1](https://github.com/nickderobertis/onevcs/compare/v0.57.0...v0.57.1) - 2026-10-29

### Performance

- *(recoverable)* bring the warm 10x recoverable decision back under 0.3 s ([#566](https://github.com/nickderobertis/onevcs/pull/566))

## [0.57.0](https://github.com/nickderobertis/onevcs/compare/v0.56.11...v0.57.0) - 2026-10-25

### Added

- [**breaking**] let a host allow exact public phrases past the private-term check ([#556](https://github.com/nickderobertis/onevcs/pull/556))

## [0.56.11](https://github.com/nickderobertis/onevcs/compare/v0.56.10...v0.56.11) - 2026-10-24

### Performance

- *(git)* answer repeated ref, repository and landing reads without spawning git again ([#540](https://github.com/nickderobertis/onevcs/pull/540))

## [0.56.10](https://github.com/nickderobertis/onevcs/compare/v0.56.9...v0.56.10) - 2026-10-24

### Performance

- *(git)* start no more git processes for the same work than before the pool fix ([#531](https://github.com/nickderobertis/onevcs/pull/531))

## [0.56.9](https://github.com/nickderobertis/onevcs/compare/v0.56.8...v0.56.9) - 2026-10-23

### Fixed

- *(session)* answer an open session's read while another caller only probes its checkout ([#529](https://github.com/nickderobertis/onevcs/pull/529))

## [0.56.8](https://github.com/nickderobertis/onevcs/compare/v0.56.7...v0.56.8) - 2026-10-23

### Fixed

- *(session)* keep concurrent sessions in one repository from replacing its shared git config ([#513](https://github.com/nickderobertis/onevcs/pull/513))

## [0.56.7](https://github.com/nickderobertis/onevcs/compare/v0.56.6...v0.56.7) - 2026-10-23

### Fixed

- *(session)* keep a process's own threads from blocking on its checkout read lease ([#523](https://github.com/nickderobertis/onevcs/pull/523))

## [0.56.6](https://github.com/nickderobertis/onevcs/compare/v0.56.5...v0.56.6) - 2026-10-22

### Fixed

- *(session)* keep every multi-step session read whole against a concurrent close ([#519](https://github.com/nickderobertis/onevcs/pull/519))

## [0.56.5](https://github.com/nickderobertis/onevcs/compare/v0.56.4...v0.56.5) - 2026-10-22

### Fixed

- *(session)* close a session safely while onevcs's own reads are inside its clone ([#517](https://github.com/nickderobertis/onevcs/pull/517))

## [0.56.4](https://github.com/nickderobertis/onevcs/compare/v0.56.3...v0.56.4) - 2026-10-21

### Added

- *(events)* carry each check's start and finish time on change-check ([#516](https://github.com/nickderobertis/onevcs/pull/516))
- *(landing)* answer several branches' landing status over one repository handle ([#497](https://github.com/nickderobertis/onevcs/pull/497))

## [0.56.3](https://github.com/nickderobertis/onevcs/compare/v0.56.2...v0.56.3) - 2026-10-19

### Fixed

- *(release)* release the crate when the tooling that builds its artifacts changes ([#484](https://github.com/nickderobertis/onevcs/pull/484))

## [0.56.2](https://github.com/nickderobertis/onevcs/compare/v0.56.1...v0.56.2) - 2026-10-19

### Added

- *(events)* report the issues a landing closes ([#482](https://github.com/nickderobertis/onevcs/pull/482))

## [0.56.1](https://github.com/nickderobertis/onevcs/compare/v0.56.0...v0.56.1) - 2026-10-18

### Fixed

- *(publish)* stop a publishing push and its gate when its publication is cancelled ([#479](https://github.com/nickderobertis/onevcs/pull/479))
- *(status)* resolve a merged change request another host opened through the repository's host ([#478](https://github.com/nickderobertis/onevcs/pull/478))

## [0.56.0](https://github.com/nickderobertis/onevcs/compare/v0.55.0...v0.56.0) - 2026-10-18

### Added

- *(publish-branch)* [**breaking**] record a resumed publication's branch and head in its own event ([#474](https://github.com/nickderobertis/onevcs/pull/474))

## [0.55.0](https://github.com/nickderobertis/onevcs/compare/v0.54.1...v0.55.0) - 2026-10-18

### Fixed

- *(publish-branch)* resume an unchanged green change at its hosted checks after its base moves ([#470](https://github.com/nickderobertis/onevcs/pull/470))
- *(pool)* [**breaking**] report admission from the slots session opening can use ([#466](https://github.com/nickderobertis/onevcs/pull/466))

## [0.54.1](https://github.com/nickderobertis/onevcs/compare/v0.54.0...v0.54.1) - 2026-10-18

### Fixed

- *(publish-branch)* keep one holder record per publication so a live holder stays visible ([#467](https://github.com/nickderobertis/onevcs/pull/467))

## [0.54.0](https://github.com/nickderobertis/onevcs/compare/v0.53.0...v0.54.0) - 2026-10-18

### Fixed

- *(boundary)* [**breaking**] answer an unanswered visibility lookup as an unavailable check, not a disclosure ([#464](https://github.com/nickderobertis/onevcs/pull/464))

## [0.53.0](https://github.com/nickderobertis/onevcs/compare/v0.52.1...v0.53.0) - 2026-10-18

### Added

- read-only host queries for release changes, checks, runs and jobs ([#450](https://github.com/nickderobertis/onevcs/pull/450))

### Fixed

- *(branch)* continue from the remote copy when the local copy adds only clean base merges ([#465](https://github.com/nickderobertis/onevcs/pull/465))

## [0.52.0](https://github.com/nickderobertis/onevcs/compare/v0.51.3...v0.52.0) - 2026-10-16

### Performance

- *(host)* skip host reads a caller already answered when opening sessions, replying and republishing ([#434](https://github.com/nickderobertis/onevcs/pull/434))

## [0.51.2](https://github.com/nickderobertis/onevcs/compare/v0.51.1...v0.51.2) - 2026-10-14

### Fixed

- *(boundary)* narrow conventional test and tooling package names ([#407](https://github.com/nickderobertis/onevcs/pull/407))

## [0.51.0](https://github.com/nickderobertis/onevcs/compare/v0.50.1...v0.51.0) - 2026-10-13

### Added

- [**breaking**] expose invocation-scoped landing events and significance ([#403](https://github.com/nickderobertis/onevcs/pull/403))

### Fixed

- *(deps)* read and write host files with serde-saphyr in place of serde_yaml_ng ([#405](https://github.com/nickderobertis/onevcs/pull/405))

## [0.50.1](https://github.com/nickderobertis/onevcs/compare/v0.50.0...v0.50.1) - 2026-10-13

### Fixed

- *(boundary)* accept root workspace members ([#399](https://github.com/nickderobertis/onevcs/pull/399))

## [0.50.0](https://github.com/nickderobertis/onevcs/compare/v0.49.0...v0.50.0) - 2026-10-13

### Added

- *(pool)* [**breaking**] run the maintenance command a repository declares in onevcs.toml ([#400](https://github.com/nickderobertis/onevcs/pull/400))

### Fixed

- *(hooks)* remove CI-duplicated pre-push checks ([#386](https://github.com/nickderobertis/onevcs/pull/386))

## [0.49.0](https://github.com/nickderobertis/onevcs/compare/v0.48.1...v0.49.0) - 2026-10-12

### Fixed

- *(retire)* [**breaking**] retire a branch as merged only on its own repository's change request merged at its head ([#381](https://github.com/nickderobertis/onevcs/pull/381))

## [0.48.1](https://github.com/nickderobertis/onevcs/compare/v0.48.0...v0.48.1) - 2026-10-12

### Added

- *(publish)* keep watching a draft while work on its head still runs, before and after an early lift ([#374](https://github.com/nickderobertis/onevcs/pull/374))

## [0.48.0](https://github.com/nickderobertis/onevcs/compare/v0.47.0...v0.48.0) - 2026-10-11

### Added

- *(session)* [**breaking**] merge a moved base on conflict and arm timed-out changes ([#372](https://github.com/nickderobertis/onevcs/pull/372))

## [0.47.0](https://github.com/nickderobertis/onevcs/compare/v0.46.0...v0.47.0) - 2026-10-11

### Added

- *(change)* read where change requests stand and retarget one to another base ([#364](https://github.com/nickderobertis/onevcs/pull/364))

## [0.46.0](https://github.com/nickderobertis/onevcs/compare/v0.45.0...v0.46.0) - 2026-10-11

### Added

- *(change)* read a change request's review comments and reply in their threads ([#360](https://github.com/nickderobertis/onevcs/pull/360))

## [0.45.0](https://github.com/nickderobertis/onevcs/compare/v0.44.1...v0.45.0) - 2026-10-11

### Added

- *(stack)* assemble a synthetic stack base from several unlanded parent branches ([#361](https://github.com/nickderobertis/onevcs/pull/361))

### Performance

- *(recoverable)* scope a labelled decision read to the sessions it selects and cut its cold git spawns ([#356](https://github.com/nickderobertis/onevcs/pull/356))

## [0.44.1](https://github.com/nickderobertis/onevcs/compare/v0.44.0...v0.44.1) - 2026-10-09

### Fixed

- read the live smoke tier's scratch repository from configuration ([#349](https://github.com/nickderobertis/onevcs/pull/349))

## [0.44.0](https://github.com/nickderobertis/onevcs/compare/v0.43.1...v0.44.0) - 2026-10-09

### Added

- implement visibility, neutral exports and publication checks ([#347](https://github.com/nickderobertis/onevcs/pull/347))

## [0.43.1](https://github.com/nickderobertis/onevcs/compare/v0.43.0...v0.43.1) - 2026-10-09

### Performance

- *(recoverable)* reuse proofs across ordinary ref churn and transport-only config ([#341](https://github.com/nickderobertis/onevcs/pull/341))

## [0.43.0](https://github.com/nickderobertis/onevcs/compare/v0.42.2...v0.43.0) - 2026-10-09

### Added

- *(recoverable)* answer decision reads cheaply and retain preserved session labels ([#332](https://github.com/nickderobertis/onevcs/pull/332))

### Fixed

- *(publish)* count a required context with no run as pending before calling checks settled ([#339](https://github.com/nickderobertis/onevcs/pull/339))

## [0.42.2](https://github.com/nickderobertis/onevcs/compare/v0.42.1...v0.42.2) - 2026-10-08

### Fixed

- *(workspace)* never reclaim a run root whose session is open or opening ([#333](https://github.com/nickderobertis/onevcs/pull/333))

## [0.42.0](https://github.com/nickderobertis/onevcs/compare/v0.41.0...v0.42.0) - 2026-10-05

### Added

- *(events)* record each gate run and each landing time a publication makes ([#313](https://github.com/nickderobertis/onevcs/pull/313))

## [0.41.0](https://github.com/nickderobertis/onevcs/compare/v0.40.3...v0.41.0) - 2026-10-05

### Added

- *(retire)* discard a deliberately kept branch that never landed with reclaim --discard ([#311](https://github.com/nickderobertis/onevcs/pull/311))

## [0.40.3](https://github.com/nickderobertis/onevcs/compare/v0.40.2...v0.40.3) - 2026-10-04

### Fixed

- *(release)* answer a squash-merged landing after its branch retires ([#301](https://github.com/nickderobertis/onevcs/pull/301))

## [0.40.2](https://github.com/nickderobertis/onevcs/compare/v0.40.1...v0.40.2) - 2026-10-03

### Added

- *(publish-branch)* resume an already verified open change at its hosted checks ([#296](https://github.com/nickderobertis/onevcs/pull/296))

## [0.40.1](https://github.com/nickderobertis/onevcs/compare/v0.40.0...v0.40.1) - 2026-10-03

### Fixed

- *(publish)* release a finished publication's workspace and stop its processes ([#294](https://github.com/nickderobertis/onevcs/pull/294))

## [0.40.0](https://github.com/nickderobertis/onevcs/compare/v0.39.0...v0.40.0) - 2026-10-03

### Added

- *(publish-branch)* [**breaking**] hold a branch for the whole of its out-of-band publication ([#292](https://github.com/nickderobertis/onevcs/pull/292))

## [0.39.0](https://github.com/nickderobertis/onevcs/compare/v0.38.0...v0.39.0) - 2026-10-03

### Fixed

- *(retire)* retire landed branches on Windows and name an unknown read ([#290](https://github.com/nickderobertis/onevcs/pull/290))

## [0.38.0](https://github.com/nickderobertis/onevcs/compare/v0.37.0...v0.38.0) - 2026-10-03

### Added

- *(publish)* [**breaking**] end the merge watch on a known conflict or a cancel ([#284](https://github.com/nickderobertis/onevcs/pull/284))

### Fixed

- *(workspace)* re-read a session record under a lock before writing it ([#289](https://github.com/nickderobertis/onevcs/pull/289))
- *(publish)* keep a pushed worktree's git environment out of its hooks ([#283](https://github.com/nickderobertis/onevcs/pull/283))

## [0.37.0](https://github.com/nickderobertis/onevcs/compare/v0.36.0...v0.37.0) - 2026-10-01

### Added

- *(session)* [**breaking**] leave a continued branch's conflicting merge for the worker to resolve ([#269](https://github.com/nickderobertis/onevcs/pull/269))

## [0.36.0](https://github.com/nickderobertis/onevcs/compare/v0.35.0...v0.36.0) - 2026-09-30

### Added

- *(publish)* [**breaking**] open every change request as a draft and lift or keep it by policy once its checks settle ([#259](https://github.com/nickderobertis/onevcs/pull/259))

## [0.35.0](https://github.com/nickderobertis/onevcs/compare/v0.34.1...v0.35.0) - 2026-09-30

### Added

- *(retire)* record branch verdicts and reuse them while inputs hold ([#256](https://github.com/nickderobertis/onevcs/pull/256))

## [0.34.1](https://github.com/nickderobertis/onevcs/compare/v0.34.0...v0.34.1) - 2026-09-26

### Fixed

- *(release)* let the release-pr check pass on a release pull request that already carries its bump ([#245](https://github.com/nickderobertis/onevcs/pull/245))

## [0.34.0](https://github.com/nickderobertis/onevcs/compare/v0.33.0...v0.34.0) - 2026-09-26

### Added

- *(branches)* retire branches that provably hold no work, and reclaim superseded ones ([#241](https://github.com/nickderobertis/onevcs/pull/241))

### Fixed

- *(release)* keep the compatibility project's lockfile in step with a release's version bump ([#244](https://github.com/nickderobertis/onevcs/pull/244))

## [0.33.0](https://github.com/nickderobertis/onevcs/compare/v0.32.2...v0.33.0) - 2026-09-26

### Added

- *(session)* take a caller's branch name to cut, and a configured prefix for every branch ([#226](https://github.com/nickderobertis/onevcs/pull/226))

## [0.32.2](https://github.com/nickderobertis/onevcs/compare/v0.32.1...v0.32.2) - 2026-09-25

### Fixed

- *(git)* serialize fetches into one checkout so concurrent sessions and landings stop racing for a ref lock ([#223](https://github.com/nickderobertis/onevcs/pull/223))

## [0.32.1](https://github.com/nickderobertis/onevcs/compare/v0.32.0...v0.32.1) - 2026-09-24

### Fixed

- *(ci)* let the visual-docs report job reach its drift gate ([#219](https://github.com/nickderobertis/onevcs/pull/219))

## [0.32.0](https://github.com/nickderobertis/onevcs/compare/v0.31.2...v0.32.0) - 2026-09-23

### Added

- *(event)* [**breaking**] own the event vocabulary and Phase, off the bus agent crate ([#205](https://github.com/nickderobertis/onevcs/pull/205))

## [0.31.2](https://github.com/nickderobertis/onevcs/compare/v0.31.1...v0.31.2) - 2026-09-23

### Documentation

- *(visual)* adopt the screencomp gate and rebuild the README around real captures ([#214](https://github.com/nickderobertis/onevcs/pull/214))

## [0.31.1](https://github.com/nickderobertis/onevcs/compare/v0.31.0...v0.31.1) - 2026-09-23

### Added

- *(api)* expose every command as a typed library operation, starting with registered identities ([#211](https://github.com/nickderobertis/onevcs/pull/211))
- *(status)* answer a reference that names no known work with a typed error ([#210](https://github.com/nickderobertis/onevcs/pull/210))

## [0.31.0](https://github.com/nickderobertis/onevcs/compare/v0.30.2...v0.31.0) - 2026-09-23

### Fixed

- *(pool)* [**breaking**] report a held slot as unavailable, not broken, and make an empty maintenance command unrepresentable ([#208](https://github.com/nickderobertis/onevcs/pull/208))

## [0.30.2](https://github.com/nickderobertis/onevcs/compare/v0.30.1...v0.30.2) - 2026-09-23

### Fixed

- *(workspace)* fail closed on unreadable session records, and scan open run roots once ([#206](https://github.com/nickderobertis/onevcs/pull/206))

## [0.30.1](https://github.com/nickderobertis/onevcs/compare/v0.30.0...v0.30.1) - 2026-09-21

### Fixed

- *(deps)* link the onemessagebus release that carries only generic bus contracts ([#193](https://github.com/nickderobertis/onevcs/pull/193))

## [0.30.0](https://github.com/nickderobertis/onevcs/compare/v0.29.1...v0.30.0) - 2026-09-21

### Added

- *(session)* label session records and filter listings by label or token, and make recoverable cheap ([#190](https://github.com/nickderobertis/onevcs/pull/190))

## [0.29.1](https://github.com/nickderobertis/onevcs/compare/v0.29.0...v0.29.1) - 2026-09-21

### Fixed

- *(publish)* readable empty-output rejections, late-merge reconciliation, reads past a corrupt clone ([#189](https://github.com/nickderobertis/onevcs/pull/189))

## [0.29.0](https://github.com/nickderobertis/onevcs/compare/v0.28.0...v0.29.0) - 2026-09-21

### Added

- *(preserve)* push an unpublished branch to its origin without publishing it ([#186](https://github.com/nickderobertis/onevcs/pull/186))

## [0.28.0](https://github.com/nickderobertis/onevcs/compare/v0.27.0...v0.28.0) - 2026-09-20

### Added

- *(sweep)* report the sweep as JSON and name every owned family the verb does not reach ([#183](https://github.com/nickderobertis/onevcs/pull/183))

## [0.27.0](https://github.com/nickderobertis/onevcs/compare/v0.26.0...v0.27.0) - 2026-09-19

### Added

- *(pool)* maintain idle slots one at a time, recording when each was last maintained ([#169](https://github.com/nickderobertis/onevcs/pull/169))

## [0.26.0](https://github.com/nickderobertis/onevcs/compare/v0.25.0...v0.26.0) - 2026-09-19

### Added

- *(session)* pool warm worktree slots per identity, lazily, returned rather than removed ([#167](https://github.com/nickderobertis/onevcs/pull/167))

## [0.25.0](https://github.com/nickderobertis/onevcs/compare/v0.24.2...v0.25.0) - 2026-09-18

### Fixed

- *(publish)* keep closing lines in a squash, backfill a late landing, and name a host-prerequisite refusal ([#163](https://github.com/nickderobertis/onevcs/pull/163))

## [0.24.2](https://github.com/nickderobertis/onevcs/compare/v0.24.1...v0.24.2) - 2026-09-17

### Fixed

- *(deps)* link the onemessagebus release that no longer carries the onejudge codec ([#156](https://github.com/nickderobertis/onevcs/pull/156))

## [0.24.1](https://github.com/nickderobertis/onevcs/compare/v0.24.0...v0.24.1) - 2026-09-16

### Fixed

- *(release)* print the resolvable reference in the recovery command ([#153](https://github.com/nickderobertis/onevcs/pull/153))

## [0.24.0](https://github.com/nickderobertis/onevcs/compare/v0.23.0...v0.24.0) - 2026-09-14

### Changed

- *(event)* take the wire envelope, the filter grammar, the stream emitter and redaction from onemessagebus ([#148](https://github.com/nickderobertis/onevcs/pull/148))

### Changed

- *(event)* [**breaking**] the envelope, its filter, the stream's emitter and reader, and redaction are `onemessagebus` 0.4.0's and `onemessagebus-agent` 0.4.0's, re-exported at the paths they had
- The minimum supported Rust version is now 1.89, which `onemessagebus` 0.4.0 requires

## [0.23.0](https://github.com/nickderobertis/onevcs/compare/v0.22.0...v0.23.0) - 2026-09-13

### Added

- *(recoverable)* scope the listing to one identity with --repo ([#145](https://github.com/nickderobertis/onevcs/pull/145))

## [0.22.0](https://github.com/nickderobertis/onevcs/compare/v0.21.0...v0.22.0) - 2026-09-13

### Added

- *(release)* read a cancelled check as no verdict, acknowledge lost baselines ([#143](https://github.com/nickderobertis/onevcs/pull/143))

## [0.21.0](https://github.com/nickderobertis/onevcs/compare/v0.20.0...v0.21.0) - 2026-09-11

### Added

- *(publish)* let a session open its change request as a draft, describe it, and mark it ready ([#138](https://github.com/nickderobertis/onevcs/pull/138))

## [0.20.0](https://github.com/nickderobertis/onevcs/compare/v0.19.3...v0.20.0) - 2026-09-11

### Added

- *(identity)* gate and report on the publication policy that is configured ([#136](https://github.com/nickderobertis/onevcs/pull/136))

## [0.19.3](https://github.com/nickderobertis/onevcs/compare/v0.19.2...v0.19.3) - 2026-09-06

### Fixed

- *(session)* bring a session clone's local base branch up to the origin ref the clone carries ([#134](https://github.com/nickderobertis/onevcs/pull/134))

## [0.19.2](https://github.com/nickderobertis/onevcs/compare/v0.19.1...v0.19.2) - 2026-09-05

### Fixed

- *(processes)* let a refused session close name an orphan as one ([#131](https://github.com/nickderobertis/onevcs/pull/131))

## [0.19.1](https://github.com/nickderobertis/onevcs/compare/v0.19.0...v0.19.1) - 2026-09-05

### Fixed

- *(landed)* publish the landing decision and make sweep decide by it ([#130](https://github.com/nickderobertis/onevcs/pull/130))

## [0.19.0](https://github.com/nickderobertis/onevcs/compare/v0.18.0...v0.19.0) - 2026-09-03

### Fixed

- stop a declining landing tier answering that landed work never landed ([#127](https://github.com/nickderobertis/onevcs/pull/127))

## [0.18.0](https://github.com/nickderobertis/onevcs/compare/v0.17.1...v0.18.0) - 2026-08-30

### Added

- let a producer declare the adoption instruction its consumers follow ([#123](https://github.com/nickderobertis/onevcs/pull/123))

## [0.17.1](https://github.com/nickderobertis/onevcs/compare/v0.17.0...v0.17.1) - 2026-08-30

### Fixed

- stop a holders read from forgetting a session whose branch still carries work ([#121](https://github.com/nickderobertis/onevcs/pull/121))

## [0.17.0](https://github.com/nickderobertis/onevcs/compare/v0.16.3...v0.17.0) - 2026-08-30

### Added

- publish a change request as a draft carrying the reason it is not ready ([#119](https://github.com/nickderobertis/onevcs/pull/119))

## [0.16.3](https://github.com/nickderobertis/onevcs/compare/v0.16.2...v0.16.3) - 2026-08-30

### Fixed

- refuse a session close that would destroy a live worktree, and rescue a dirty one ([#117](https://github.com/nickderobertis/onevcs/pull/117))

## [0.16.2](https://github.com/nickderobertis/onevcs/compare/v0.16.1...v0.16.2) - 2026-08-29

### Changed

- *(release)* declare release targets in the canonical release-targets.toml ([#115](https://github.com/nickderobertis/onevcs/pull/115))

## [0.16.1](https://github.com/nickderobertis/onevcs/compare/v0.16.0...v0.16.1) - 2026-08-29

### Fixed

- *(release)* accept an npm scoped name as a registry identifier ([#113](https://github.com/nickderobertis/onevcs/pull/113))

## [0.16.0](https://github.com/nickderobertis/onevcs/compare/v0.15.10...v0.16.0) - 2026-08-29

### Added

- *(release)* answer a repository's targets from its own declaration and the host's ([#112](https://github.com/nickderobertis/onevcs/pull/112))
- *(release)* read what a repository declares it publishes ([#110](https://github.com/nickderobertis/onevcs/pull/110))

## [0.15.10](https://github.com/nickderobertis/onevcs/compare/v0.15.9...v0.15.10) - 2026-08-29

### Fixed

- *(events)* hand back every release of a landing, whatever order it became visible ([#107](https://github.com/nickderobertis/onevcs/pull/107))

## [0.15.8](https://github.com/nickderobertis/onevcs/compare/v0.15.7...v0.15.8) - 2026-08-28

### Added

- *(release)* declare this repository's release targets and prove them complete ([#103](https://github.com/nickderobertis/onevcs/pull/103))

## [0.15.7](https://github.com/nickderobertis/onevcs/compare/v0.15.6...v0.15.7) - 2026-08-28

### Fixed

- *(status)* decide a landing against a base fresh enough to answer it ([#101](https://github.com/nickderobertis/onevcs/pull/101))

## [0.15.6](https://github.com/nickderobertis/onevcs/compare/v0.15.5...v0.15.6) - 2026-08-28

### Fixed

- *(workspace)* keep a run root a live session is still working in ([#99](https://github.com/nickderobertis/onevcs/pull/99))

## [0.15.5](https://github.com/nickderobertis/onevcs/compare/v0.15.4...v0.15.5) - 2026-08-28

### Fixed

- *(host)* stop refusing a check name for carrying whitespace ([#97](https://github.com/nickderobertis/onevcs/pull/97))

## [0.15.4](https://github.com/nickderobertis/onevcs/compare/v0.15.3...v0.15.4) - 2026-08-26

### Fixed

- *(status)* decide a landing from the change request the record already names ([#94](https://github.com/nickderobertis/onevcs/pull/94))

## [0.15.3](https://github.com/nickderobertis/onevcs/compare/v0.15.2...v0.15.3) - 2026-08-26

### Fixed

- *(git)* verify a publication with the branch's own hooks, not the lender's ([#92](https://github.com/nickderobertis/onevcs/pull/92))

## [0.15.2](https://github.com/nickderobertis/onevcs/compare/v0.15.1...v0.15.2) - 2026-08-26

### Fixed

- end a captured command's collection on its pipes rather than on a clock ([#89](https://github.com/nickderobertis/onevcs/pull/89))

## [0.15.1](https://github.com/nickderobertis/onevcs/compare/v0.15.0...v0.15.1) - 2026-08-25

### Fixed

- finish captured commands on process exit ([#87](https://github.com/nickderobertis/onevcs/pull/87))

## [0.15.0](https://github.com/nickderobertis/onevcs/compare/v0.14.1...v0.15.0) - 2026-08-25

### Fixed

- name the evidence behind a rejected push and read a stream an earlier build wrote ([#86](https://github.com/nickderobertis/onevcs/pull/86))
- bind a merge-path verdict to the commit the publication just pushed ([#84](https://github.com/nickderobertis/onevcs/pull/84))

## [0.14.1](https://github.com/nickderobertis/onevcs/compare/v0.14.0...v0.14.1) - 2026-08-25

### Fixed

- prove a run root is abandoned from its session record, not from a lease nothing holds ([#82](https://github.com/nickderobertis/onevcs/pull/82))

## [0.14.0](https://github.com/nickderobertis/onevcs/compare/v0.13.0...v0.14.0) - 2026-08-24

### Added

- *(events)* correlate release phases and retried sessions ([#80](https://github.com/nickderobertis/onevcs/pull/80))

## [0.13.0](https://github.com/nickderobertis/onevcs/compare/v0.12.3...v0.13.0) - 2026-08-24

### Added

- track the releases that follow a landed change ([#78](https://github.com/nickderobertis/onevcs/pull/78))

## [0.12.2](https://github.com/nickderobertis/onevcs/compare/v0.12.1...v0.12.2) - 2026-08-23

### Changed

- drop the red/green mutation-evidence suite ([#74](https://github.com/nickderobertis/onevcs/pull/74))

## [0.12.1](https://github.com/nickderobertis/onevcs/compare/v0.12.0...v0.12.1) - 2026-08-23

### Fixed

- make the judged tier replay one verdict per tree, base and judge configuration ([#70](https://github.com/nickderobertis/onevcs/pull/70))

## [0.12.0](https://github.com/nickderobertis/onevcs/compare/v0.11.1...v0.12.0) - 2026-08-23

### Fixed

- report a push that landed and a merge path that could not be read as what it is ([#71](https://github.com/nickderobertis/onevcs/pull/71))

## [0.11.1](https://github.com/nickderobertis/onevcs/compare/v0.11.0...v0.11.1) - 2026-08-23

### Fixed

- refuse to reap a session worktree holding commits its branch does not ([#68](https://github.com/nickderobertis/onevcs/pull/68))

## [0.11.0](https://github.com/nickderobertis/onevcs/compare/v0.10.0...v0.11.0) - 2026-08-21

### Added

- *(rules)* [**breaking**] make the repository's own merge path the only verifier ([#65](https://github.com/nickderobertis/onevcs/pull/65))

## [0.10.0](https://github.com/nickderobertis/onevcs/compare/v0.9.0...v0.10.0) - 2026-08-21

### Added

- *(publish)* evidence every publication failure, and watch an auto-merge to its end ([#63](https://github.com/nickderobertis/onevcs/pull/63))

## [0.9.0](https://github.com/nickderobertis/onevcs/compare/v0.8.1...v0.9.0) - 2026-08-20

### Added

- *(status)* [**breaking**] decide landing from history, and never resume a landed branch ([#61](https://github.com/nickderobertis/onevcs/pull/61))

## [0.8.1](https://github.com/nickderobertis/onevcs/compare/v0.8.0...v0.8.1) - 2026-08-20

### Added

- *(sweep)* reclaim the publication workspaces, and stop what they left running ([#59](https://github.com/nickderobertis/onevcs/pull/59))

## [0.8.0](https://github.com/nickderobertis/onevcs/compare/v0.7.0...v0.8.0) - 2026-08-20

### Added

- *(session)* continue a pinned branch that already exists ([#57](https://github.com/nickderobertis/onevcs/pull/57))

## [0.7.0](https://github.com/nickderobertis/onevcs/compare/v0.6.1...v0.7.0) - 2026-08-19

### Added

- *(publish)* carry a caller's body onto every branch-keyed landing ([#53](https://github.com/nickderobertis/onevcs/pull/53))

## [0.6.1](https://github.com/nickderobertis/onevcs/compare/v0.6.0...v0.6.1) - 2026-08-18

### Added

- *(publish)* put the composed subject to the repository's own commit-msg hook ([#51](https://github.com/nickderobertis/onevcs/pull/51))

## [0.6.0](https://github.com/nickderobertis/onevcs/compare/v0.5.0...v0.6.0) - 2026-08-17

### Fixed

- *(branch)* [**breaking**] refuse copies of a branch that no other copy carries ([#49](https://github.com/nickderobertis/onevcs/pull/49))

## [0.5.0](https://github.com/nickderobertis/onevcs/compare/v0.4.2...v0.5.0) - 2026-08-16

### Added

- report what became of a piece of work, and make a branch reachable ([#47](https://github.com/nickderobertis/onevcs/pull/47))

## [0.4.2](https://github.com/nickderobertis/onevcs/compare/v0.4.1...v0.4.2) - 2026-08-16

### Fixed

- *(workspace)* open at the real remote tip, and reuse a pinned branch's worktree ([#45](https://github.com/nickderobertis/onevcs/pull/45))

## [0.4.1](https://github.com/nickderobertis/onevcs/compare/v0.4.0...v0.4.1) - 2026-08-16

### Added

- *(publish)* replay a stacked branch, and lease the push it rewrote ([#43](https://github.com/nickderobertis/onevcs/pull/43))

## [0.4.0](https://github.com/nickderobertis/onevcs/compare/v0.3.1...v0.4.0) - 2026-08-16

### Added

- open a change request with the caller's own body ([#40](https://github.com/nickderobertis/onevcs/pull/40))

## [0.3.1](https://github.com/nickderobertis/onevcs/compare/v0.3.0...v0.3.1) - 2026-08-16

### Fixed

- find preserved work and refuse a pin you cannot honour ([#38](https://github.com/nickderobertis/onevcs/pull/38))

## [0.3.0](https://github.com/nickderobertis/onevcs/compare/v0.2.10...v0.3.0) - 2026-08-15

### Added

- publish a completed branch by name, and guide every refusal ([#36](https://github.com/nickderobertis/onevcs/pull/36))

## [0.2.10](https://github.com/nickderobertis/onevcs/compare/v0.2.9...v0.2.10) - 2026-08-15

### Fixed

- *(gate)* drain both gate pipes so a loud gate cannot deadlock ([#34](https://github.com/nickderobertis/onevcs/pull/34))

## [0.2.9](https://github.com/nickderobertis/onevcs/compare/v0.2.8...v0.2.9) - 2026-08-15

### Fixed

- *(github)* fetch a coloured check log; never store a failure as one ([#32](https://github.com/nickderobertis/onevcs/pull/32))

## [0.2.8](https://github.com/nickderobertis/onevcs/compare/v0.2.7...v0.2.8) - 2026-08-15

### Fixed

- *(publish)* refuse an empty-diff PR; raise the title limit to 120 ([#30](https://github.com/nickderobertis/onevcs/pull/30))

## [0.2.7](https://github.com/nickderobertis/onevcs/compare/v0.2.6...v0.2.7) - 2026-08-15

### Added

- filter a session's event stream ([#26](https://github.com/nickderobertis/onevcs/pull/26))

## [0.2.6](https://github.com/nickderobertis/onevcs/compare/v0.2.5...v0.2.6) - 2026-08-13

### Added

- expose workspace holder enumeration ([#24](https://github.com/nickderobertis/onevcs/pull/24))

## [0.2.5](https://github.com/nickderobertis/onevcs/compare/v0.2.4...v0.2.5) - 2026-08-12

### Fixed

- identify live session owner processes soundly ([#21](https://github.com/nickderobertis/onevcs/pull/21))

## [0.2.4](https://github.com/nickderobertis/onevcs/compare/v0.2.3...v0.2.4) - 2026-08-12

### Fixed

- simplify canonical Windows paths for Git ([#19](https://github.com/nickderobertis/onevcs/pull/19))

## [0.2.3](https://github.com/nickderobertis/onevcs/compare/v0.2.2...v0.2.3) - 2026-08-12

### Added

- report which live sessions hold a repository identity ([#16](https://github.com/nickderobertis/onevcs/pull/16))

## [0.2.2](https://github.com/nickderobertis/onevcs/compare/v0.2.1...v0.2.2) - 2026-08-12

### Fixed

- read check state through an API a fine-grained token can reach ([#15](https://github.com/nickderobertis/onevcs/pull/15))

## [0.2.1](https://github.com/nickderobertis/onevcs/compare/v0.2.0...v0.2.1) - 2026-08-11

### Added

- serve publish, close, and events through the provider seam ([#11](https://github.com/nickderobertis/onevcs/pull/11))

## [0.2.0](https://github.com/nickderobertis/onevcs/compare/v0.1.3...v0.2.0) - 2026-08-10

### Added

- [**breaking**] version the file-backed state and check its bytes in ([#9](https://github.com/nickderobertis/onevcs/pull/9))

## [0.1.3](https://github.com/nickderobertis/onevcs/compare/v0.1.2...v0.1.3) - 2026-08-09

### Added

- let a consumer choose the provenance trailer prefix ([#7](https://github.com/nickderobertis/onevcs/pull/7))

## [0.1.2](https://github.com/nickderobertis/onevcs/compare/v0.1.1...v0.1.2) - 2026-08-09

### Fixed

- *(release)* make the release archive resolve every file it names ([#5](https://github.com/nickderobertis/onevcs/pull/5))

## [0.1.1](https://github.com/nickderobertis/onevcs/compare/v0.1.0...v0.1.1) - 2026-08-08

### Added

- port e2e suite and implement the onevcs contract ([#1](https://github.com/nickderobertis/onevcs/pull/1))

## [0.1.0](https://github.com/nickderobertis/onevcs/releases/tag/v0.1.0) - 2026-08-08

### Added

- bootstrap onevcs as the approved contract, interface-only

### Documentation

- keep the subtree instructions to what is only true here

### Fixed

- hand the npm journeys a workspace root Node can resolve
- clear the llmlint tier's second pass on the new suite
- scope the check-field suppression to the field it sits on
- settle the second llmlint pass on prose and script output
- clear the llmlint tier's findings on the bootstrap
