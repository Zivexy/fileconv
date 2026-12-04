//! Small runtime primitives shared by engines, platform and the pipeline.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::error::{ConvError, Result};

/// Cooperative cancellation flag. Cheap to clone; all clones share the state.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// Returns `Err(Cancelled)` if cancellation was requested.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(ConvError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Receives progress updates (`fraction` in `0.0..=1.0`).
pub trait ProgressSink: Send + Sync {
    fn report(&self, fraction: f32, message: Option<&str>);
}

impl<F> ProgressSink for F
where
    F: Fn(f32, Option<&str>) + Send + Sync,
{
    fn report(&self, fraction: f32, message: Option<&str>) {
        self(fraction, message)
    }
}

/// Progress sink that ignores everything.
pub struct NoProgress;

impl ProgressSink for NoProgress {
    fn report(&self, _fraction: f32, _message: Option<&str>) {}
}
