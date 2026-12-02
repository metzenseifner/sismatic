//! Reads the recordings a device reports and hands finished ones to ingest.
use sismatic_store::ReadStore;

/// The fields this worker reads, newest first.
pub async fn recordings(store: &dyn ReadStore, device: String) -> usize {
    store
        .latest(device, "RECORDING_EVENTS".to_owned())
        .await
        .ok()
        .flatten()
        .map_or(0, |_| 1)
}
