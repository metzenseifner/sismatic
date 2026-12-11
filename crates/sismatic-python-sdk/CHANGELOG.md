# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/metzenseifner/sismatic/compare/v1.0.0...v2.0.0) - 2026-12-11

### Added

- *(core)* enable schema generation
- [**breaking**] namespaced config under sismatic with json schema

## [0.10.0](https://github.com/metzenseifner/sismatic/compare/v0.9.1...v0.10.0) - 2026-11-26

### Added

- *(core)* reboot device command
- *(python)* Add support for raw sis in python

### Other

- Smp reboot ([#83](https://github.com/metzenseifner/sismatic/pull/83))

## [0.9.0](https://github.com/metzenseifner/sismatic/compare/v0.8.0...v0.9.0) - 2026-11-24

### Added

- recording_events state integers mapped to semantics
- recorder events support

## [0.8.0](https://github.com/metzenseifner/sismatic/compare/v0.7.5...v0.8.0) - 2026-10-23

### Added

- *(core)* publisher and language now queriable

## [0.7.1](https://github.com/metzenseifner/sismatic/compare/v0.7.0...v0.7.1) - 2026-09-17

### Other

- improve top level README to emphasize sismatic-server

## [0.4.1](https://github.com/metzenseifner/sismatic/compare/v0.4.0...v0.4.1) - 2026-09-05

### Added

- *(core)* SisError guards parsers (especially plain_text) from device error codes e.g. E13

### Other

- command disambiguity by renaming category of commands to writings corresponding to readings.

## [0.4.0](https://github.com/metzenseifner/sismatic/compare/v0.3.1...v0.4.0) - 2026-08-26

### Added

- *(core)* add rtmp stream support write side
- *(core)* add streams 1 2 3 queries

## [0.3.0](https://github.com/metzenseifner/sismatic/compare/v0.2.25...v0.3.0) - 2026-08-22

### Added

- [**breaking**] add group endpoints to readings

## [0.2.25](https://github.com/metzenseifner/sismatic/compare/v0.2.24...v0.2.25) - 2026-08-14

### Other

- build: publish linux-aarch64 wheels
- release tooling: internal path dependencies carry a version requirement again
  (`version = "0"`), without which release-plz cannot package the workspace. Cut
  by hand to move the release baseline off the v0.2.24 tag, whose tree cannot be
  packaged; no library changes since 0.2.24.

## [0.2.24](https://github.com/metzenseifner/sismatic/compare/v0.2.23...v0.2.24) - 2026-08-10

### Added

- add new GET HTTP routes to read fields from the store

## [0.2.20](https://github.com/metzenseifner/sismatic/compare/v0.2.19...v0.2.20) - 2026-07-27

### Other

- update Cargo.lock dependencies
