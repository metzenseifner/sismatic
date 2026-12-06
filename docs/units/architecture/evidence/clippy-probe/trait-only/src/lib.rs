//! The alias, in a crate whose clippy.toml denies only the trait.

pub fn row_alias(drain: ports::outbox::DynWriteDrain) -> u32 {
    drain.claim()
}
