# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/metzenseifner/sismatic/compare/v1.0.0...v2.0.0) - 2026-12-18

### Added

- sisctl, sismatic-client and sismatic-sdk over the HTTP API; unix socket; server-side write-name admission; sislab and sismatic-python-facade renames
- [**breaking**] versioned server config with generated json schema
- [**breaking**] namespaced config under sismatic with json schema

## [0.10.1](https://github.com/metzenseifner/sismatic/compare/v0.10.0...v0.10.1) - 2026-11-27

### Other

- make api docs terse
- clean up reboot api comment

## [0.10.0](https://github.com/metzenseifner/sismatic/compare/v0.9.1...v0.10.0) - 2026-11-26

### Added

- *(http)* reboot device over the write path

## [0.9.0](https://github.com/metzenseifner/sismatic/compare/v0.8.0...v0.9.0) - 2026-11-24

### Added

- *(http)* [**breaking**] WHERE filters devices, filter filters results of subset
- recording_events state integers mapped to semantics
- *(sismatic-core)* simulated device server binary

### Fixed

- fixup! feat: recorder events support

### Other

- openapi check compares ui and server drift

## [0.8.0](https://github.com/metzenseifner/sismatic/compare/v0.7.5...v0.8.0) - 2026-10-23

### Added

- *(core)* publisher and language now queriable ([#71](https://github.com/metzenseifner/sismatic/pull/71))
- *(core)* publisher and language now queriable

## [0.7.2](https://github.com/metzenseifner/sismatic/compare/v0.7.1...v0.7.2) - 2026-10-14

### Added

- integrated sismatic ui into http-api
- add generated typescript types from openapi schema

### Other

- all crates and http-ui contribute to release-plz version increments. Mov http-ui into sismatic-http-api.

## [0.7.0](https://github.com/metzenseifner/sismatic/compare/v0.6.1...v0.7.0) - 2026-09-17

### Added

- [**breaking**] core changes to support disabled fields

## [0.6.1](https://github.com/metzenseifner/sismatic/compare/v0.6.0...v0.6.1) - 2026-09-07

### Added

- add support for dynamic configuration changes and kubernetes Co… ([#54](https://github.com/metzenseifner/sismatic/pull/54))
- add support for dynamic configuration changes and kubernetes ConfigMap.

## [0.6.0](https://github.com/metzenseifner/sismatic/compare/v0.5.0...v0.6.0) - 2026-09-07

### Added

- *(sismatic-http-api)* [**breaking**] a group contains the desired_recording_state based on the latest write so that it is clear what the expected state of a groups members should be

## [0.5.0](https://github.com/metzenseifner/sismatic/compare/v0.4.1...v0.5.0) - 2026-09-07

### Added

- [**breaking**] add group sync state to groups as dededicated state
- add endpoint to query over entire fleet

## [0.4.1](https://github.com/metzenseifner/sismatic/compare/v0.4.0...v0.4.1) - 2026-09-05

### Added

- *(http-api)* add exploratory endpoints

### Other

- rename readings>reads, writings>writes
- rename "phase" to "desired_recording_state"
- command disambiguity by renaming category of commands to writings corresponding to readings.

## [0.4.0](https://github.com/metzenseifner/sismatic/compare/v0.3.1...v0.4.0) - 2026-08-26

### Added

- routes are now scoped by domain ([#40](https://github.com/metzenseifner/sismatic/pull/40))

### Fixed

- *(http-api)* drift from commands to actual paths served

## [0.3.1](https://github.com/metzenseifner/sismatic/compare/v0.3.0...v0.3.1) - 2026-08-25

### Added

- openapi ui switch to scalar ui from swagger ui

## [0.3.0](https://github.com/metzenseifner/sismatic/compare/v0.2.25...v0.3.0) - 2026-08-22

### Added

- [**breaking**] add group endpoints to readings
- status codes improved for consumer error handling
- give ApiError a rejection reason distinguisher for consumer
- add device catalog support
- add write support to sismatic-store
