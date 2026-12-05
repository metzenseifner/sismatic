//! `sismatic-translate`: the mappings between the device model and the wire
//! contract.
//!
//! `sismatic-api-types` re-declares the shapes a client sees instead of
//! depending on `sismatic-core`, so that no front-end gains a compile path to
//! the device library. The price is that two enums describe one datum, and they
//! can drift apart. Every function that maps one onto the other lives here, so
//! a variant added on either side is a build error in one crate:
//!
//! | Module     | Direction                                   | Used by                   |
//! |------------|---------------------------------------------|---------------------------|
//! | [`value`]  | a decoded device value → `ReadValue`        | `sismatic-sync`, `sismatic-intent-relay` |
//! | [`status`] | connectivity and auto-disabled fields → DTO | `sismatic-server`         |
//! | [`intent`] | `Intent` → `Instruction`                    | `sismatic-intent-relay`   |
//!
//! In the vocabulary of *Patterns of Enterprise Application Architecture* this
//! crate is a Mapper: it lets two models stay independent of each other, and is
//! known to neither. In Domain-Driven Design terms it is the anti-corruption
//! layer between the device model and the published language of the API.
//!
//! # The drift sentinel
//!
//! Every `match` over a mapped enum is written without a `_ =>` wildcard arm. A
//! new variant in `sismatic-core` or in `sismatic-api-types` stops this crate
//! compiling until the new case is handled. Do not add a catch-all arm: the
//! wildcard is the one construct that could hide a new variant.
//!
//! # What may not live here
//!
//! Anything with an effect. The dependency list is the two models plus
//! `serde_json`, and it stays that way: a mapping that needs a clock, a socket
//! or a store belongs to the crate that owns that effect.

pub mod intent;
pub mod status;
pub mod value;
