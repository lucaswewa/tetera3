//! A thread that passes on what a service tells through a channel: a job's events to its
//! run's invocation, here, and a device's events to its Thing's, in the crates that serve
//! devices and the status.
//!
//! The contracts tell through [`std::sync::mpsc`] channels, which an async Thing can't wait
//! on: a [`Forwarder`] waits on one in a thread of its own, and gives each thing told to a
//! closure, which sends it on, to an event of the Thing's or a channel of tokio's, until it
//! is stopped.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Error, Result};

/// How often the thread looks whether it has been stopped while nothing is told.
const LOOK: Duration = Duration::from_millis(100);

/// The thread, and what stops it: none before it starts, and once it is stopped.
type Running = Option<(Arc<AtomicBool>, JoinHandle<()>)>;

/// A thread that gives a closure each thing a channel tells, until it is stopped, the
/// closure says that there is no one left to pass it to, or no one is left to tell it.
///
/// ```
/// use std::sync::mpsc::channel;
/// use tetera_api_core::forward::Forwarder;
///
/// let (tell, told) = channel();
/// let (pass, passed) = channel();
/// let forwarder = Forwarder::new();
/// forwarder.start("example", told, move |n: u32| pass.send(n * 2).is_ok())?;
/// tell.send(21).unwrap();
/// assert_eq!(passed.recv().unwrap(), 42);
/// forwarder.stop_blocking();
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Default)]
pub struct Forwarder(Mutex<Running>);

impl Forwarder {
    /// A forwarder, not yet started.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a thread named `name` that gives `pass` each thing `told` tells, in order,
    /// until it is stopped, `pass` gives `false` to say that there is no one left to pass
    /// it to, or `told` has no one left to tell it. One started already is stopped first.
    /// [`ErrorKind::Internal`](tetera_core::ErrorKind) if the thread won't start.
    pub fn start<T: Send + 'static>(
        &self,
        name: &str,
        told: Receiver<T>,
        mut pass: impl FnMut(T) -> bool + Send + 'static,
    ) -> Result<()> {
        self.stop_blocking();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while !stopping.load(Ordering::Acquire) {
                    match told.recv_timeout(LOOK) {
                        Ok(one) => {
                            if !pass(one) {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| Error::internal(format!("the {name} thread won't start: {e}")))?;
        *self.lock() = Some((stop, thread));
        Ok(())
    }

    /// Stops it, and waits for its thread to end, as [`stop_blocking`](Self::stop_blocking)
    /// does, but off the async threads.
    pub async fn stop(&self) {
        let running = self.lock().take();
        if let Some((stop, thread)) = running {
            stop.store(true, Ordering::Release);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }

    /// Stops it, and waits in this thread for its thread to end: within a tenth of a second
    /// if it is waiting to be told, or once its closure returns if it is in it.
    pub fn stop_blocking(&self) {
        let running = self.lock().take();
        if let Some((stop, thread)) = running {
            stop.store(true, Ordering::Release);
            let _ = thread.join();
        }
    }

    /// Whether it was started, and not stopped.
    pub fn is_running(&self) -> bool {
        self.lock().is_some()
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        // Told to stop, the thread ends by itself; it isn't waited for here.
        if let Some((stop, _)) = self.lock().take() {
            stop.store(true, Ordering::Release);
        }
    }
}

impl std::fmt::Debug for Forwarder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forwarder")
            .field("running", &self.is_running())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// How long a test waits for what it expects, in real time, before it fails: a safety
    /// net, never a measure.
    const NET: Duration = Duration::from_secs(10);

    /// Whether what `passing` gives gets no more: its thread has ended, and dropped it.
    fn over(passing: &Receiver<u32>) -> bool {
        passing.recv_timeout(NET) == Err(RecvTimeoutError::Disconnected)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_passes_each_on_in_order_until_it_is_stopped() {
        let (tell, told) = channel();
        let (pass, passed) = channel();
        let forwarder = Forwarder::new();
        assert!(!forwarder.is_running());
        let on = move |one| pass.send(one).is_ok();
        forwarder.start("test", told, on).unwrap();
        assert!(forwarder.is_running());
        for one in [1, 2, 3] {
            tell.send(one).unwrap();
        }
        let next = || passed.recv_timeout(NET).unwrap();
        assert_eq!([next(), next(), next()], [1, 2, 3]);
        forwarder.stop().await;
        assert!(!forwarder.is_running());
        assert!(over(&passed));
        forwarder.stop().await;
    }

    #[test]
    fn it_ends_by_itself_with_no_one_to_pass_to_and_no_more_to_be_told() {
        for gone in [true, false] {
            let (tell, told) = channel();
            let (pass, passed) = channel();
            let forwarder = Forwarder::new();
            let on = move |one| pass.send(one).is_ok() && !gone;
            forwarder.start("test", told, on).unwrap();
            tell.send(1).unwrap();
            assert_eq!(passed.recv_timeout(NET), Ok(1));
            // What it is told by, kept, if it is to end by what `pass` says.
            let kept = gone.then_some(tell);
            assert!(over(&passed), "gone: {gone}");
            drop(kept);
        }
    }

    #[test]
    fn starting_it_again_stops_the_thread_it_had() {
        let (first, first_told) = channel::<u32>();
        let (pass, passed) = channel();
        let forwarder = Forwarder::new();
        let on = move |one| pass.send(one).is_ok();
        forwarder.start("first", first_told, on).unwrap();
        let (second, second_told) = channel::<u32>();
        let (pass_again, passed_again) = channel();
        forwarder
            .start("second", second_told, move |one| {
                pass_again.send(one).is_ok()
            })
            .unwrap();
        // The first thread has ended, and dropped what it passed to.
        assert!(over(&passed));
        drop(first);
        second.send(7).unwrap();
        assert_eq!(passed_again.recv_timeout(NET), Ok(7));
        forwarder.stop_blocking();
        assert!(over(&passed_again));
    }
}
