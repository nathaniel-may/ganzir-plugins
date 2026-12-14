//! Scoped tracing dispatchers for tests that log from parallel threads.

use std::sync::LazyLock;

use tracing::{Dispatch, Subscriber, level_filters::LevelFilter};

pub(crate) fn dispatch(subscriber: impl Subscriber + Send + Sync + 'static) -> Dispatch {
    // With one registered dispatcher, tracing can cache a callsite's interest
    // from a thread without a subscriber. A permanent OFF dispatcher makes
    // tracing consult the registry while each test keeps its own scoped writer.
    static DISABLED: LazyLock<Dispatch> = LazyLock::new(|| {
        Dispatch::new(
            tracing_subscriber::fmt()
                .with_max_level(LevelFilter::OFF)
                .finish(),
        )
    });
    LazyLock::force(&DISABLED);
    Dispatch::new(subscriber)
}
