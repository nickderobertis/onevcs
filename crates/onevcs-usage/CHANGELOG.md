# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.2](https://github.com/nickderobertis/onevcs/compare/onevcs-usage-v0.1.1...onevcs-usage-v0.1.2) - 2026-12-24

### Fixed

- *(usage)* run the real gh when the shim's recorder is gone, and charge nothing for authenticated 304 replies ([#843](https://github.com/nickderobertis/onevcs/pull/843))

## [0.1.1](https://github.com/nickderobertis/onevcs/compare/onevcs-usage-v0.1.0...onevcs-usage-v0.1.1) - 2026-12-19

### Added

- *(usage)* report where the account's GitHub quota went, per quota owner, from local and CI records ([#807](https://github.com/nickderobertis/onevcs/pull/807))

## [0.1.0](https://github.com/nickderobertis/onevcs/releases/tag/onevcs-usage-v0.1.0) - 2026-12-18

### Added

- *(usage)* add the onevcs-usage crate, the one record every GitHub usage writer and reader shares ([#805](https://github.com/nickderobertis/onevcs/pull/805))
