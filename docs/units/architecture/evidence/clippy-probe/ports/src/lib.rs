//! A port, its alias, and an adapter, shaped like `sismatic_store::outbox`.
pub mod outbox {
    use std::sync::Arc;

    pub trait WriteDrain {
        fn claim(&self) -> u32;
    }

    pub type DynWriteDrain = Arc<dyn WriteDrain>;

    /// The concrete adapter, which only the composition root and tests name.
    pub struct Adapter;

    impl WriteDrain for Adapter {
        fn claim(&self) -> u32 {
            1
        }
    }
}

pub use outbox::WriteDrain;
