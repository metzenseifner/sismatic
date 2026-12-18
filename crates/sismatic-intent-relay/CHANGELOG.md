# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.1](https://github.com/metzenseifner/sismatic/compare/v2.0.0...v2.0.1) - 2026-12-18

### Fixed

- race on recording state. now ignores stale recording states.

## [2.0.0](https://github.com/metzenseifner/sismatic/compare/v1.0.0...v2.0.0) - 2026-12-18

### Added

- add device and field to msg in sync log entries
- log device config for every intent warning

## [0.10.0](https://github.com/metzenseifner/sismatic/compare/v0.9.1...v0.10.0) - 2026-11-26

### Added

- *(http)* reboot device over the write path
- *(core)* catalog switch from declarative to procedural attribute macros
