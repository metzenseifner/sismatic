//! Every way of naming the denied port, one per `row_*` function; the docs
//! build maps each diagnostic to the function it points into.

pub fn row_use() -> u32 {
    use ports::outbox::WriteDrain;
    WriteDrain::claim(&ports::outbox::Adapter)
}

pub fn row_dyn(drain: &dyn ports::outbox::WriteDrain) -> u32 {
    drain.claim()
}

pub fn row_bound<T: ports::outbox::WriteDrain>(drain: &T) -> u32 {
    drain.claim()
}

pub fn row_alias(drain: ports::outbox::DynWriteDrain) -> u32 {
    drain.claim()
}

pub fn row_reexport(drain: &dyn ports::WriteDrain) -> u32 {
    drain.claim()
}

pub fn row_impl() -> u32 {
    #[allow(dead_code)]
    struct Local;
    impl ports::outbox::WriteDrain for Local {
        fn claim(&self) -> u32 {
            0
        }
    }
    0
}

pub fn row_ufcs(adapter: &ports::outbox::Adapter) -> u32 {
    <ports::outbox::Adapter as ports::outbox::WriteDrain>::claim(adapter)
}

pub fn row_glob(adapter: &ports::outbox::Adapter) -> u32 {
    use ports::outbox::*;
    adapter.claim()
}

#[expect(clippy::disallowed_types, reason = "the probe of an expect attribute")]
pub fn row_expect(drain: &dyn ports::outbox::WriteDrain) -> u32 {
    drain.claim()
}
