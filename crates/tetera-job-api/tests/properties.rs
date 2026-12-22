//! Property tests: progress is always made sound; a spec is refused exactly when a field is
//! wrong; and the fair lock, taken and let go in any order without waiting, is held as a
//! model of it says.

use proptest::prelude::*;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind, ManualClock};
use tetera_job_api::{Claim, FairLock, InstrumentLock, JobSpec, LockGuard, LockUse, Progress};

fn kind_ok(kind: &str) -> bool {
    !kind.is_empty()
        && kind.chars().count() <= 64
        && kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

fn text_ok(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 200 && !text.chars().any(char::is_control)
}

proptest! {
    #[test]
    fn progress_is_always_made_sound(
        fraction in proptest::option::of(any::<f64>()),
        done in any::<u64>(),
        total in proptest::option::of(any::<u64>()),
    ) {
        let mut asked = Progress::new("x").with_items(done, total);
        asked.fraction = fraction;
        let p = asked.normalised();
        prop_assert_eq!(p.fraction.is_some(), fraction.is_some_and(|f| !f.is_nan()));
        prop_assert!(p.fraction.is_none_or(|f| (0.0..=1.0).contains(&f)));
        prop_assert!(p.completed().is_none_or(|f| (0.0..=1.0).contains(&f)));
        let items = p.items.expect("the items given");
        prop_assert_eq!(items.done, done);
        prop_assert!(items.total.is_none_or(|t| t >= done));
    }

    #[test]
    fn a_spec_is_refused_exactly_when_a_field_is_wrong(
        kind in "[a-z0-9_.]{0,70}|[A-Za-z !]{1,5}",
        title in ".{0,210}",
        owner in "[a-z ]{0,3}",
    ) {
        let spec = JobSpec::new(kind.clone(), title.clone(), owner.clone(), LockUse::OptOut);
        let problems = spec.problems();
        for (field, ok) in [("kind", kind_ok(&kind)), ("title", text_ok(&title)), ("owner", text_ok(&owner))] {
            let named = problems.iter().any(|p| p.starts_with(&format!("{field}: ")));
            prop_assert_eq!(named, !ok, "{}: {:?}", field, problems);
        }
        match spec.check() {
            Ok(()) => prop_assert!(problems.is_empty()),
            Err(e) => {
                prop_assert_eq!(e.kind(), ErrorKind::InvalidArgument);
                prop_assert_eq!(e.message(), problems.join("; "));
            }
        }
    }

    #[test]
    fn the_fair_lock_is_held_as_a_model_says(
        steps in proptest::collection::vec((0usize..3, any::<bool>()), 0..60),
    ) {
        let lock = FairLock::new(Arc::new(ManualClock::default()));
        let claims: Vec<Claim> = (0..3).map(|n| Claim::action("p", format!("w{n}"), "p")).collect();
        // The model: each work's guards. At most one work has any.
        let mut guards: Vec<Vec<LockGuard>> = (0..3).map(|_| Vec::new()).collect();
        for (who, take) in steps {
            let holder = (0..3).find(|&n| !guards[n].is_empty());
            if take {
                match lock.acquire(&claims[who], Duration::ZERO, &Cancel::new()) {
                    Ok(guard) => {
                        prop_assert!(holder.is_none_or(|h| h == who), "{who} took {holder:?}'s lock");
                        guards[who].push(guard);
                    }
                    Err(e) => {
                        prop_assert!(holder.is_some_and(|h| h != who), "{who} refused a lock it may take");
                        prop_assert_eq!(e.kind(), ErrorKind::Busy);
                    }
                }
            } else {
                guards[who].pop();
            }
            let holder = (0..3).find(|&n| !guards[n].is_empty());
            let expected = holder.map(|n| (claims[n].work, guards[n].len() as u32));
            let status = lock.status();
            prop_assert_eq!(status.holder.map(|h| (h.claim.work, h.depth)), expected);
            prop_assert!(status.waiting.is_empty());
        }
    }
}
