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

## [0.10.0](https://github.com/metzenseifner/sismatic/compare/v0.9.1...v0.10.0) - 2026-11-26

### Added

- *(http)* reboot device over the write path

## [0.9.0](https://github.com/metzenseifner/sismatic/compare/v0.8.0...v0.9.0) - 2026-11-24

### Added

- *(http)* [**breaking**] WHERE filters devices, filter filters results of subset
- recording_events state integers mapped to semantics
- recorder events support
