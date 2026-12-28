//! Writes WPKeep's own events to daily files, and keeps two weeks of them.

use std::path::Path;

use tracing::Subscriber;
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::{
    Layer, filter::filter_fn, fmt::MakeWriter, layer::SubscriberExt, registry,
};

const DAYS_KEPT: usize = 14;

/// Starts logging for the whole app. Call it once.
pub fn start(folder: &Path) -> Result<(), InitError> {
    // Reported by the builder below if it matters.
    let _ = std::fs::create_dir_all(folder);
    let files = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("wpkeep")
        .filename_suffix("log")
        .max_log_files(DAYS_KEPT)
        .build(folder)?;
    // Fails only when logging has already started.
    let _ = tracing::subscriber::set_global_default(subscriber(files));
    Ok(())
}

/// Leaves out events from libraries. They can contain raw server output,
/// which WPKeep has no way to check for secrets.
pub fn subscriber<W>(writer: W) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    registry().with(
        tracing_subscriber::fmt::layer()
            .json()
            .with_writer(writer)
            .with_filter(filter_fn(|event| {
                event.target().starts_with("wpkeep") && *event.level() <= tracing::Level::INFO
            })),
    )
}
