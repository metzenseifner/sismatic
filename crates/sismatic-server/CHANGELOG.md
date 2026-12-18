# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/metzenseifner/sismatic/compare/v1.0.0...v2.0.0) - 2026-12-18

### Added

- sisctl, sismatic-client and sismatic-sdk over the HTTP API; unix socket; server-side write-name admission; sislab and sismatic-python-facade renames
- add device and field to msg in sync log entries
- logging config input at startup
- [**breaking**] versioned server config with generated json schema
- [**breaking**] namespaced config under sismatic with json schema

### Fixed

- fixup! feat: sisctl, sismatic-client and sismatic-sdk over the HTTP API; unix socket; server-side write-name admission; sislab and sismatic-python-facade renames

### Other

- *(server)* provide config examples in toml and yaml

## [0.10.1](https://github.com/metzenseifner/sismatic/compare/v0.10.0...v0.10.1) - 2026-11-27

### Added

- *(server)* --device-host / --device-port-base, sharing the simulator's placement rule

## [0.10.0](https://github.com/metzenseifner/sismatic/compare/v0.9.1...v0.10.0) - 2026-11-26

### Added

- *(core)* reboot device command
- *(core)* catalog switch from declarative to procedural attribute macros

## [0.9.0](https://github.com/metzenseifner/sismatic/compare/v0.8.0...v0.9.0) - 2026-11-24

### Added

- recorder events support
- *(sismatic-core)* simulated device server binary

### Other

- openapi check compares ui and server drift

## [0.7.3](https://github.com/metzenseifner/sismatic/compare/v0.7.2...v0.7.3) - 2026-10-16

### Added

- *(sismatic-server)* env vars are printable from cli.

## [0.7.2](https://github.com/metzenseifner/sismatic/compare/v0.7.1...v0.7.2) - 2026-10-14

### Added

- *(http-ui)* Grid up to 6 works on 15inch macbooks
- integrated sismatic ui into http-api
