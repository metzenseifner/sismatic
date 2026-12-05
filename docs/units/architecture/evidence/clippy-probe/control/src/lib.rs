//! The `use` of the consumer, in a crate with no clippy.toml.

pub fn row_use() -> u32 {
    use ports::outbox::WriteDrain;
    WriteDrain::claim(&ports::outbox::Adapter)
}
