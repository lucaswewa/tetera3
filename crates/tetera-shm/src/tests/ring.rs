//! A ring's regions: held by one take until released, reused after that, never before.

use super::*;
use proptest::prelude::*;
use std::collections::BTreeSet;
use tetera_core::{Clock, SystemClock};

#[test]
fn a_region_is_reused_once_released_and_not_before() {
    let ring = Ring::new(2).unwrap();
    let a = ring.take(100).unwrap();
    let b = ring.take(100).unwrap();
    assert_ne!(a.name(), b.name());
    let busy = ring.take(1).unwrap_err();
    assert_eq!(busy.kind(), ErrorKind::Busy);
    assert_eq!(busy.message(), "all 2 regions of the ring are held");
    let name = a.name().to_owned();
    drop(a);
    let again = ring.take(50).unwrap();
    assert_eq!(again.name(), name, "reused");
    assert_eq!(again.bytes(), 50);
    let stats = ring.stats();
    assert_eq!(
        (stats.regions, stats.held, stats.kept, stats.made),
        (2, 2, 0, 2)
    );
    drop((b, again));
    assert_eq!((ring.stats().held, ring.stats().kept), (0, 2));
}

#[test]
fn the_smallest_kept_region_that_holds_the_bytes_is_taken() {
    let ring = Ring::new(3).unwrap();
    let sizes = [PAGE, 3 * PAGE, 2 * PAGE];
    let regions: Vec<Region> = sizes.iter().map(|&b| ring.take(b).unwrap()).collect();
    let names: Vec<String> = regions.iter().map(|r| r.name().to_owned()).collect();
    drop(regions);
    let middle = ring.take(PAGE + 1).unwrap();
    assert_eq!(middle.name(), names[2], "the 2-page region");
    let least = ring.take(1).unwrap();
    assert_eq!(least.name(), names[0], "the 1-page region");
    let most = ring.take(3 * PAGE).unwrap();
    assert_eq!(most.name(), names[1]);
    assert_eq!(ring.stats().made, 3);
}

#[test]
fn a_full_ring_makes_a_larger_region_in_place_of_its_smallest() {
    let ring = Ring::new(2).unwrap();
    let small = ring.take(1).unwrap();
    let smaller = small.name().to_owned();
    let large = ring.take(2 * PAGE).unwrap();
    let kept = large.name().to_owned();
    drop((small, large));
    // Each slot has a region, neither large enough.
    let larger = ring.take(3 * PAGE).unwrap();
    assert_eq!(ring.stats().made, 3);
    let gone = Mapping::open(&smaller, 1, Access::Read);
    assert_eq!(kind(gone), Some(ErrorKind::NotFound), "the smallest went");
    assert!(
        Mapping::open(&kept, 1, Access::Read).is_ok(),
        "the other is kept"
    );
    assert_eq!(ring.stats().kept, 1);
    drop(larger);

    // With a slot empty, one is made beside those kept.
    let ring = Ring::new(2).unwrap();
    let small = ring.take(1).unwrap();
    let name = small.name().to_owned();
    drop(small);
    let large = ring.take(2 * PAGE).unwrap();
    assert_ne!(large.name(), name);
    assert!(Mapping::open(&name, 1, Access::Read).is_ok(), "kept");
    assert_eq!((ring.stats().made, ring.stats().kept), (2, 1));
}

#[test]
fn a_region_holds_the_bytes_it_was_taken_for_alone() {
    let ring = Ring::new(1).unwrap();
    let mut region = ring.take(10).unwrap();
    assert_eq!(region.bytes(), 10);
    assert_eq!(
        message(region.write(0, &[1_u16; 6])),
        "6 samples of 2 bytes from byte 0 are past a region of 10 bytes"
    );
    assert_eq!(
        message(region.write(10, &[1_u8])),
        "1 samples of 1 bytes from byte 10 are past a region of 10 bytes"
    );
    let mut words = [7_u16; 2];
    assert_eq!(
        message(region.read(7, &mut words)),
        "2 samples of 2 bytes from byte 7 are past a region of 10 bytes"
    );
    assert!(region.read(usize::MAX, &mut words).is_err(), "wraps round");
    assert_eq!(words, [7, 7]);
    region.write(8, &[1_u16]).unwrap();
    region.write::<u8>(10, &[]).unwrap();
    // A worker opens it by its name and its bytes.
    let seen = Mapping::open(region.name(), region.bytes(), Access::Read).unwrap();
    let mut bytes = [9_u8; 10];
    seen.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [0, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
}

#[test]
fn a_region_taken_again_holds_what_it_held() {
    let ring = Ring::new(1).unwrap();
    let mut region = ring.take(4).unwrap();
    region.write(0, &[1_u8, 2, 3, 4]).unwrap();
    drop(region);
    let region = ring.take(2).unwrap();
    let mut bytes = [0_u8; 2];
    region.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [1, 2], "not cleared");
}

#[test]
fn a_region_given_up_goes_and_is_never_taken_again() {
    let ring = Ring::new(1).unwrap();
    let region = ring.take(100).unwrap();
    let name = region.name().to_owned();
    region.discard();
    let stats = ring.stats();
    assert_eq!((stats.held, stats.kept), (0, 0));
    let gone = Mapping::open(&name, 1, Access::Read);
    assert_eq!(kind(gone), Some(ErrorKind::NotFound));
    let next = ring.take(100).unwrap();
    assert_ne!(next.name(), name);
    assert_eq!(ring.stats().made, 2);
}

#[test]
fn a_held_region_outlives_its_ring_and_goes_when_it_drops() {
    let ring = Ring::new(2).unwrap();
    let kept = ring.take(1).unwrap();
    let kept_name = kept.name().to_owned();
    drop(kept);
    let mut held = ring.take(PAGE + 1).unwrap();
    drop(ring);
    let gone = Mapping::open(&kept_name, 1, Access::Read);
    assert_eq!(
        kind(gone),
        Some(ErrorKind::NotFound),
        "what it kept went with it"
    );
    held.write(0, &[3_u8]).unwrap();
    let name = held.name().to_owned();
    drop(held);
    let gone = Mapping::open(&name, 1, Access::Read);
    assert_eq!(kind(gone), Some(ErrorKind::NotFound));
}

#[test]
fn a_take_that_cant_make_its_region_holds_nothing() {
    let ring = Ring::new(1).unwrap();
    assert!(ring.take(1 << 46).is_err());
    assert_eq!(ring.stats().held, 0);
    assert!(ring.take(1).is_ok());
    assert_eq!(message(ring.take(0)), "a region of no bytes");
    assert_eq!(message(Ring::new(0)), "a ring of no regions");
}

#[test]
fn a_ring_names_each_mapping_it_lets_go_once_and_no_other() {
    let ring = Ring::new(2).unwrap();
    let small = ring.take(1).unwrap();
    let smaller = small.name().to_owned();
    let large = ring.take(2 * PAGE).unwrap();
    let kept = large.name().to_owned();
    drop((small, large));
    let again = ring.take(PAGE).unwrap();
    assert_eq!(again.name(), smaller, "reused");
    drop(again);
    assert!(
        ring.gone().is_empty(),
        "a region released or reused is kept"
    );

    // A larger mapping takes the place of the smallest kept one.
    let larger = ring.take(3 * PAGE).unwrap();
    assert_eq!(ring.gone(), [smaller]);
    assert!(ring.gone().is_empty(), "each is named once");

    // Regions given up, a new one and one reused.
    let given = larger.name().to_owned();
    larger.discard();
    let reused = ring.take(1).unwrap();
    assert_eq!(reused.name(), kept);
    reused.discard();
    let gone = ring.gone();
    assert_eq!(gone, [given, kept]);
    for name in gone {
        let open = Mapping::open(&name, 1, Access::Read);
        assert_eq!(kind(open), Some(ErrorKind::NotFound), "{name} went");
    }

    // A take that can't make its larger mapping has let the smaller one go all the same.
    let ring = Ring::new(1).unwrap();
    let name = ring.take(1).unwrap().name().to_owned();
    assert!(ring.take(1 << 46).is_err());
    assert_eq!(ring.gone(), [name.as_str()]);
    let open = Mapping::open(&name, 1, Access::Read);
    assert_eq!(kind(open), Some(ErrorKind::NotFound));
}

#[test]
fn a_view_of_a_regions_capacity_holds_whatever_it_is_taken_for_next() {
    let ring = Ring::new(1).unwrap();
    let region = ring.take(10).unwrap();
    assert_eq!((region.bytes(), region.capacity()), (10, PAGE));
    // A worker keeps its view of the whole mapping from frame to frame.
    let view = Mapping::open(region.name(), region.capacity(), Access::Read).unwrap();
    let past = Mapping::open(region.name(), region.capacity() + 1, Access::Read);
    assert_eq!(kind(past), Some(ErrorKind::InvalidArgument));
    let name = region.name().to_owned();
    drop(region);

    let mut region = ring.take(PAGE).unwrap();
    assert_eq!(region.name(), name);
    assert_eq!((region.bytes(), region.capacity()), (PAGE, PAGE));
    let frame: Vec<u8> = (0..=u8::MAX).cycle().take(PAGE).collect();
    region.write(0, &frame).unwrap();
    let mut seen = vec![0_u8; PAGE];
    view.read(0, &mut seen).unwrap();
    assert_eq!(seen, frame, "through the view of the first take");
    drop(region);

    // A take past its capacity gets a mapping in its place, and the ring names the one let go,
    // which the worker's view keeps until it goes too.
    let region = ring.take(PAGE + 1).unwrap();
    assert_ne!(region.name(), name);
    assert_eq!(region.capacity(), 2 * PAGE);
    assert_eq!(ring.gone(), [name.as_str()]);
    assert!(
        Mapping::open(&name, 1, Access::Read).is_ok(),
        "the view keeps it"
    );
    drop(view);
    let open = Mapping::open(&name, 1, Access::Read);
    assert_eq!(kind(open), Some(ErrorKind::NotFound));
}

#[test]
fn threads_take_and_release_regions_each_its_own() {
    let ring = Ring::new(3).unwrap();
    let clock = SystemClock::new();
    std::thread::scope(|scope| {
        for thread in 0..4_u8 {
            let (ring, clock) = (ring.clone(), &clock);
            scope.spawn(move || {
                for round in 0..50_u8 {
                    // Four threads, three regions: a take that finds them held tries again,
                    // within the net, past which no region was released.
                    let tried = clock.now();
                    let mut region = loop {
                        match ring.take(PAGE) {
                            Ok(region) => break region,
                            Err(e) => assert_eq!(e.kind(), ErrorKind::Busy),
                        }
                        let waited = clock.now().saturating_since(tried);
                        assert!(waited < NET, "no region was released");
                        std::thread::yield_now();
                    };
                    region.write(0, &[thread, round]).unwrap();
                    std::thread::yield_now();
                    let mut back = [0_u8; 2];
                    region.read(0, &mut back).unwrap();
                    assert_eq!(back, [thread, round], "another take wrote it");
                }
            });
        }
    });
    let stats = ring.stats();
    assert_eq!(stats.held, 0);
    assert!(stats.made <= 3, "{stats:?}");
    assert_eq!(stats.kept as u64, stats.made);
}

/// A step of a ring's use: a take of so many bytes, or the release of a region held, or its
/// giving up, by its place among them.
#[derive(Debug, Clone)]
enum Step {
    Take(usize),
    Release(usize),
    Discard(usize),
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let step = prop_oneof![
        2 => (1..3 * PAGE).prop_map(Step::Take),
        2 => any::<usize>().prop_map(Step::Release),
        1 => any::<usize>().prop_map(Step::Discard),
    ];
    prop::collection::vec(step, 1..40)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Each region taken is marked as its own; a region lent to two takes at once would show
    /// the second's mark when the first is released.
    #[test]
    fn a_region_still_held_is_never_lent_again(regions in 1_usize..5, steps in steps()) {
        let ring = Ring::new(regions).unwrap();
        let mut held: Vec<(Region, u8)> = Vec::new();
        for (n, step) in steps.into_iter().enumerate() {
            match step {
                Step::Take(bytes) => match ring.take(bytes) {
                    Ok(mut region) => {
                        prop_assert!(held.len() < regions);
                        prop_assert_eq!(region.bytes(), bytes);
                        let lent = held.iter().any(|(other, _)| other.name() == region.name());
                        prop_assert!(!lent, "{} lent twice", region.name());
                        let mark = n as u8;
                        region.write(0, &vec![mark; bytes]).unwrap();
                        held.push((region, mark));
                    }
                    Err(e) => {
                        prop_assert_eq!(e.kind(), ErrorKind::Busy);
                        prop_assert_eq!(held.len(), regions);
                    }
                },
                Step::Release(i) if !held.is_empty() => {
                    let (region, mark) = held.swap_remove(i % held.len());
                    let mut bytes = vec![0_u8; region.bytes()];
                    region.read(0, &mut bytes).unwrap();
                    prop_assert!(bytes.iter().all(|&b| b == mark), "written by another take");
                }
                Step::Discard(i) if !held.is_empty() => {
                    let (region, _) = held.swap_remove(i % held.len());
                    region.discard();
                }
                Step::Release(_) | Step::Discard(_) => {}
            }
            let stats = ring.stats();
            prop_assert_eq!(stats.held, held.len());
            prop_assert!(stats.held + stats.kept <= regions);
        }
    }

    /// Each mapping the ring lets go is named once, after it went, and while one is held or
    /// kept it is never named.
    #[test]
    fn a_ring_names_each_mapping_once_it_has_gone(regions in 1_usize..5, steps in steps()) {
        let ring = Ring::new(regions).unwrap();
        let mut held: Vec<Region> = Vec::new();
        let (mut lent, mut named) = (BTreeSet::new(), BTreeSet::new());
        for step in steps {
            match step {
                Step::Take(bytes) => {
                    if let Ok(region) = ring.take(bytes) {
                        lent.insert(region.name().to_owned());
                        held.push(region);
                    }
                }
                Step::Release(i) if !held.is_empty() => drop(held.swap_remove(i % held.len())),
                Step::Discard(i) if !held.is_empty() => held.swap_remove(i % held.len()).discard(),
                Step::Release(_) | Step::Discard(_) => {}
            }
            for name in ring.gone() {
                prop_assert!(lent.contains(&name), "{} was never lent", name);
                prop_assert!(!held.iter().any(|r| r.name() == name), "{} is held", name);
                let open = Mapping::open(&name, 1, Access::Read);
                prop_assert_eq!(kind(open), Some(ErrorKind::NotFound), "{} is there", name);
                prop_assert!(named.insert(name.clone()), "{} named twice", name);
            }
        }
        // What was never named is there still, held or kept for the next take.
        for name in lent.difference(&named) {
            prop_assert!(Mapping::open(name, 1, Access::Read).is_ok(), "{} went unnamed", name);
        }
        let stats = ring.stats();
        prop_assert_eq!(lent.len() - named.len(), stats.held + stats.kept);
        prop_assert_eq!(lent.len() as u64, stats.made);
    }
}
