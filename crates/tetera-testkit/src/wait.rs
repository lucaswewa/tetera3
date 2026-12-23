//! Waiting for a condition: it is looked at until it holds, at pauses that grow from 2 ms to
//! 100 ms. A wait's time limit is a net, that catches what would otherwise hang, never a
//! measure: what a test waits for is the condition, and it fails only if the condition never
//! comes. The limits are timed by a [`Clock`], the system's unless one is given.

use std::future::Future;
use std::time::Duration;
use tetera_core::{Clock, Error, Result, SystemClock};

/// The net a test's waits take when nothing calls for another: 30 s.
pub const NET: Duration = Duration::from_secs(30);

/// The first pause between two looks.
const FIRST_PAUSE: Duration = Duration::from_millis(2);

/// The longest pause between two looks.
const LONGEST_PAUSE: Duration = Duration::from_millis(100);

/// Looks at `check` until it gives a value: that value. If `net` passes first, the error
/// says that `what` didn't come, and is of the kind `timeout`.
pub fn until_blocking<T>(what: &str, net: Duration, check: impl FnMut() -> Option<T>) -> Result<T> {
    until_blocking_on(&SystemClock::new(), what, net, check)
}

/// [`until_blocking`], timed by `clock`.
pub fn until_blocking_on<T>(
    clock: &dyn Clock,
    what: &str,
    net: Duration,
    mut check: impl FnMut() -> Option<T>,
) -> Result<T> {
    let deadline = clock.now().saturating_add(net);
    let mut pause = FIRST_PAUSE;
    loop {
        if let Some(value) = check() {
            return Ok(value);
        }
        if clock.now() >= deadline {
            return Err(missed(what, net));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// Looks at `check` until it gives a value, as [`until_blocking`] does, without holding up
/// the async runtime.
pub async fn until<T, F, Fut>(what: &str, net: Duration, check: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    until_on(&SystemClock::new(), what, net, check).await
}

/// [`until`], timed by `clock`.
pub async fn until_on<T, F, Fut>(
    clock: &dyn Clock,
    what: &str,
    net: Duration,
    mut check: F,
) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = clock.now().saturating_add(net);
    let mut pause = FIRST_PAUSE;
    loop {
        if let Some(value) = check().await {
            return Ok(value);
        }
        if clock.now() >= deadline {
            return Err(missed(what, net));
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// `future`'s output, if it comes within `net`; otherwise the error says that `what` didn't
/// come.
pub async fn within<T>(what: &str, net: Duration, future: impl Future<Output = T>) -> Result<T> {
    let timed = tokio::time::timeout(net, future).await;
    timed.map_err(|_| missed(what, net))
}

/// The error of a wait for `what` whose net, `net`, passed.
fn missed(what: &str, net: Duration) -> Error {
    Error::timeout(format!("{what} didn't come within {net:?}, the wait's net"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::{ErrorKind, ManualClock, UtcTime};

    #[test]
    fn a_condition_is_looked_at_until_it_holds() {
        let clock = ManualClock::new(UtcTime::UNIX_EPOCH);
        let mut looks = 0;
        let held = until_blocking_on(&clock, "the third look", NET, || {
            looks += 1;
            (looks == 3).then_some(looks)
        });
        assert_eq!(held.unwrap(), 3);
    }

    #[test]
    fn a_condition_that_never_holds_fails_once_the_net_has_passed() {
        let clock = ManualClock::new(UtcTime::UNIX_EPOCH);
        let mut looks = 0;
        let missed = until_blocking_on(&clock, "a miracle", Duration::from_secs(3), || {
            looks += 1;
            clock.advance(Duration::from_secs(1));
            None::<()>
        });
        let missed = missed.unwrap_err();
        assert_eq!(missed.kind(), ErrorKind::Timeout);
        assert!(
            missed
                .message()
                .starts_with("a miracle didn't come within 3s"),
            "{missed}"
        );
        assert_eq!(looks, 3, "the net was looked at after each look");
    }

    #[tokio::test]
    async fn the_async_waits_are_the_same() {
        let clock = ManualClock::new(UtcTime::UNIX_EPOCH);
        let mut looks = 0;
        let held = until_on(&clock, "the second look", NET, || {
            looks += 1;
            std::future::ready((looks == 2).then_some("held"))
        });
        assert_eq!(held.await.unwrap(), "held");
        let never = until_on(&clock, "never", Duration::ZERO, || {
            std::future::ready(None::<()>)
        });
        assert_eq!(never.await.unwrap_err().kind(), ErrorKind::Timeout);
        assert_eq!(within("now", NET, async { 7 }).await.unwrap(), 7);
        let late = within("late", Duration::ZERO, std::future::pending::<()>()).await;
        assert!(late.unwrap_err().message().starts_with("late didn't come"));
    }
}
