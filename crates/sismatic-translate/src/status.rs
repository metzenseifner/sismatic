//! Mapping a device's live state onto the wire: its connectivity and the fields
//! it has been observed to refuse.
//!
//! The adapter that reads these off the registry is
//! `sismatic_server::status::RegistryStatus`. It stays in the composition root
//! because it implements a store port; the mappings it applies live here,
//! beside the other device-to-wire mappings.

use sismatic_api_types::{AutoDisabledField, ConnectionStatus};
use sismatic_core::devices::auto_disabled::AutoDisabledField as CoreAutoDisabled;
use sismatic_core::devices::device::Connectivity;

/// Map core's connectivity onto the wire enum.
///
/// Wildcard-free, so a fifth [`Connectivity`] state is a build error here until
/// someone decides what a client should be told about it. [`ConnectionStatus`]
/// has one variant this cannot produce, `Unknown`, which is reserved for the id
/// the registry does not hold at all.
pub const fn connection_to_dto(connectivity: Connectivity) -> ConnectionStatus {
    // Principle: total, wildcard-free match (algebraic data types): a fifth `Connectivity` state
    // fails to compile here until someone decides what a client is told.
    match connectivity {
        Connectivity::Warm => ConnectionStatus::Warm,
        Connectivity::Busy => ConnectionStatus::Busy,
        Connectivity::Cold => ConnectionStatus::Cold,
        Connectivity::Gated => ConnectionStatus::Gated,
    }
}

/// Map core's learned-veto entry onto the wire shape.
///
/// The one lossy step is deliberate: a `Duration` becomes whole seconds,
/// because the wire spells every other delay that way (`interval_secs`,
/// `retry_in_secs`) and a self-heal window is configured in seconds to begin
/// with. A sub-second remainder would be reporting precision the setting that
/// produced it never had.
pub fn auto_disabled_to_dto(field: CoreAutoDisabled) -> AutoDisabledField {
    // Think: truncate `retry_in` to whole seconds, the unit every other delay on the wire uses
    // and the unit `self_heal_secs` is configured in.
    AutoDisabledField {
        name: field.name,
        refusals: field.refusals,
        disabled: field.disabled,
        retry_in_secs: field.retry_in.map(|wait| wait.as_secs()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn maps_every_connectivity_state() {
        for (core, wire) in [
            (Connectivity::Warm, ConnectionStatus::Warm),
            (Connectivity::Busy, ConnectionStatus::Busy),
            (Connectivity::Cold, ConnectionStatus::Cold),
            (Connectivity::Gated, ConnectionStatus::Gated),
        ] {
            assert_eq!(connection_to_dto(core), wire);
        }
    }

    /// The sub-second remainder is dropped, not rounded: 599.9 s is reported as
    /// 599.
    #[test]
    fn a_retry_window_is_truncated_to_whole_seconds() {
        let field = CoreAutoDisabled {
            name: "STREAM_2_NAME".into(),
            refusals: 2,
            disabled: true,
            retry_in: Some(Duration::from_millis(599_900)),
        };
        assert_eq!(
            auto_disabled_to_dto(field),
            AutoDisabledField {
                name: "STREAM_2_NAME".into(),
                refusals: 2,
                disabled: true,
                retry_in_secs: Some(599),
            }
        );
    }
}
