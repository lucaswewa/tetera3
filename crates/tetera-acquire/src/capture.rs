//! The capture buffer (ADR-0023): captures held in memory until they are saved, as
//! OpenFlexure's `capture_to_memory` and `save_from_memory` hold them, ported from
//! microscope's.
//!
//! Each capture gets the next id, counting from 1. A capture is added with a `buffer_max`,
//! the most the buffer may then hold, and the oldest go to make room. Taking a capture out
//! removes it; taking the latest, without an id, empties the buffer, so older captures
//! can't be saved out of order by mistake. A capture is a copy, so it holds none of the
//! camera's buffers, however long it is kept. Each capture added is told to the buffer's
//! subscribers, as the `preview` Thing's `captured` event tells the app's live image.

use crate::bus::lock;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use tetera_core::frame::HostAllocator;
use tetera_core::{Error, Frame, FramePool, Result};

/// `frame`'s pixels and metadata in a buffer of their own, out of the pool it came from.
pub fn copied(frame: &Frame) -> Result<Frame> {
    let pool = FramePool::new(*frame.layout(), 1, &HostAllocator)?;
    let mut copy = pool.take()?;
    copy.data_mut().copy_from_slice(frame.data());
    *copy.meta_mut() = frame.meta().clone();
    // The pool goes once the copy is made; its one buffer is freed when the copy drops.
    Ok(copy.freeze())
}

/// Captures in memory, by id.
#[derive(Default)]
pub struct CaptureBuffer {
    inner: Mutex<Inner>,
    /// Who is told of each capture added.
    told: Mutex<Vec<Sender<Captured>>>,
}

/// A capture added to the buffer, as [`CaptureBuffer::subscribe`] tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Captured {
    /// Its id.
    pub id: u64,
}

#[derive(Default)]
struct Inner {
    last_id: u64,
    /// Oldest first.
    captures: VecDeque<(u64, Frame)>,
}

impl fmt::Debug for CaptureBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureBuffer")
            .field("ids", &self.ids())
            .finish()
    }
}

impl CaptureBuffer {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a copy of `frame`, first dropping the oldest so that at most `buffer_max` (at
    /// least 1) are held with it: its id. Each subscriber is told, once it is held.
    pub fn add(&self, frame: &Frame, buffer_max: usize) -> Result<u64> {
        let capture = copied(frame)?;
        let id = {
            let mut inner = lock(&self.inner);
            while inner.captures.len() >= buffer_max.max(1) {
                inner.captures.pop_front();
            }
            inner.last_id += 1;
            let id = inner.last_id;
            inner.captures.push_back((id, capture));
            id
        };
        // A subscriber that has gone is forgotten.
        lock(&self.told).retain(|tell| tell.send(Captured { id }).is_ok());
        Ok(id)
    }

    /// Each capture added from now on, told once it is held, whoever added it, in the order
    /// of their ids. A copy that fails is told to no one.
    pub fn subscribe(&self) -> Receiver<Captured> {
        let (tell, told) = channel();
        lock(&self.told).push(tell);
        told
    }

    /// The capture `id`, or with none the latest, and its id, left in the buffer.
    pub fn get(&self, id: Option<u64>) -> Option<(u64, Frame)> {
        let inner = lock(&self.inner);
        match id {
            Some(id) => inner.captures.iter().find(|(held, _)| *held == id).cloned(),
            None => inner.captures.back().cloned(),
        }
    }

    /// Takes out the capture `id`, or with none the latest, emptying the buffer.
    pub fn take(&self, id: Option<u64>) -> Option<Frame> {
        let mut inner = lock(&self.inner);
        match id {
            Some(id) => {
                let index = inner.captures.iter().position(|(held, _)| *held == id)?;
                inner.captures.remove(index).map(|(_, capture)| capture)
            }
            None => {
                let latest = inner.captures.pop_back().map(|(_, capture)| capture);
                inner.captures.clear();
                latest
            }
        }
    }

    /// Saves the capture `id`, or with none the latest, through `save`, given its id and its
    /// frame, outside the buffer's lock. It is taken out only once `save` succeeds, so a save
    /// that fails loses nothing; the latest's save empties the buffer of it and of every
    /// capture before it, leaving any added meanwhile. [`ErrorKind::NotFound`] if the buffer
    /// has no such capture.
    ///
    /// [`ErrorKind::NotFound`]: tetera_core::ErrorKind::NotFound
    pub fn save<T>(
        &self,
        id: Option<u64>,
        save: impl FnOnce(u64, &Frame) -> Result<T>,
    ) -> Result<T> {
        let Some((found, frame)) = self.get(id) else {
            let held = self.ids();
            return Err(Error::not_found(match id {
                Some(id) => format!("no capture {id} is in memory; it holds {held:?}"),
                None => "no capture is in memory".to_owned(),
            }));
        };
        let saved = save(found, &frame)?;
        let mut inner = lock(&self.inner);
        match id {
            Some(_) => inner.captures.retain(|(held, _)| *held != found),
            None => inner.captures.retain(|(held, _)| *held > found),
        }
        Ok(saved)
    }

    /// The ids held, oldest first.
    pub fn ids(&self) -> Vec<u64> {
        lock(&self.inner)
            .captures
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }

    /// How many are held.
    pub fn len(&self) -> usize {
        lock(&self.inner).captures.len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Empties the buffer.
    pub fn clear(&self) {
        lock(&self.inner).captures.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::{ErrorKind, FrameLayout, PixelFormat};

    /// A frame `width` pixels wide, from a pool of its own of two.
    fn frame(width: u32) -> (Frame, FramePool) {
        let layout = FrameLayout::new(PixelFormat::Mono8, width, 1).unwrap();
        let pool = FramePool::new(layout, 2, &HostAllocator).unwrap();
        let mut f = pool.take().unwrap();
        f.data_mut()[0] = width as u8;
        f.meta_mut().seq = u64::from(width);
        (f.freeze(), pool)
    }

    fn capture(width: u32) -> Frame {
        frame(width).0
    }

    #[test]
    fn holds_at_most_buffer_max_captures_and_finds_them_by_id() {
        let buffer = CaptureBuffer::new();
        assert_eq!(buffer.add(&capture(1), 1).unwrap(), 1);
        assert_eq!(buffer.add(&capture(2), 3).unwrap(), 2);
        assert_eq!(buffer.add(&capture(3), 3).unwrap(), 3);
        assert_eq!(buffer.ids(), [1, 2, 3]);
        // Room for two: the oldest goes.
        assert_eq!(buffer.add(&capture(4), 3).unwrap(), 4);
        assert_eq!(buffer.ids(), [2, 3, 4]);
        assert_eq!(buffer.add(&capture(5), 2).unwrap(), 5);
        assert_eq!(buffer.ids(), [4, 5]);

        assert_eq!(buffer.take(Some(4)).expect("held").layout().width, 4);
        assert!(buffer.take(Some(4)).is_none(), "taken out");
        assert!(buffer.take(Some(1)).is_none(), "dropped");
        assert_eq!(buffer.ids(), [5]);
        // 0 is taken as 1.
        assert_eq!(buffer.add(&capture(6), 0).unwrap(), 6);
        assert_eq!((buffer.ids(), buffer.len()), (vec![6], 1));
        assert!(format!("{buffer:?}").contains("[6]"));
    }

    #[test]
    fn taking_the_latest_empties_the_buffer() {
        let buffer = CaptureBuffer::new();
        assert!(buffer.take(None).is_none());
        for width in 1..=3 {
            buffer.add(&capture(width), 5).unwrap();
        }
        assert_eq!(buffer.take(None).expect("held").layout().width, 3);
        assert!(buffer.is_empty());
        buffer.add(&capture(4), 5).unwrap();
        buffer.clear();
        assert!(buffer.take(None).is_none());
    }

    #[test]
    fn a_capture_is_a_copy_that_holds_none_of_the_cameras_buffers() {
        let buffer = CaptureBuffer::new();
        let (original, pool) = frame(7);
        let id = buffer.add(&original, 1).unwrap();
        drop(original);
        assert_eq!(pool.stats().in_use, 0, "the camera's buffer is back");
        let (_, kept) = buffer.get(Some(id)).unwrap();
        assert_eq!(
            (kept.data()[0], kept.meta().seq),
            (7, 7),
            "pixels and metadata"
        );
    }

    #[test]
    fn a_save_takes_a_capture_out_only_once_it_succeeds() {
        let buffer = CaptureBuffer::new();
        for width in 1..=3 {
            buffer.add(&capture(width), 5).unwrap();
        }
        // A save that fails loses nothing.
        let failed = buffer.save(Some(2), |_, _| -> Result<()> {
            Err(Error::hardware("disk full"))
        });
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::Hardware);
        assert_eq!(buffer.ids(), [1, 2, 3]);
        // A save by id takes that one out.
        let saved = buffer.save(Some(2), |id, f| Ok((id, f.layout().width)));
        assert_eq!(saved.unwrap(), (2, 2));
        assert_eq!(buffer.ids(), [1, 3]);
        // The latest's save takes it and those before it, but not one added meanwhile.
        let saved = buffer.save(None, |id, f| {
            buffer.add(&capture(9), 5)?;
            Ok((id, f.layout().width))
        });
        assert_eq!(saved.unwrap(), (3, 3));
        assert_eq!(buffer.ids(), [4], "added while the latest was saved");
        let e = buffer.save(Some(1), |_, _| Ok(())).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().contains("it holds [4]"), "{e}");
        buffer.clear();
        let e = buffer.save(None, |_, _| Ok(())).unwrap_err();
        assert_eq!(e.to_string(), "no capture is in memory");
    }

    #[test]
    fn each_capture_added_is_told_to_each_subscriber_and_one_gone_is_forgotten() {
        let buffer = CaptureBuffer::new();
        buffer.add(&capture(1), 5).unwrap();
        let first = buffer.subscribe();
        let second = buffer.subscribe();
        assert_eq!(buffer.add(&capture(2), 5).unwrap(), 2);
        drop(second);
        // The oldest going to make room isn't told: only what is added.
        assert_eq!(buffer.add(&capture(3), 1).unwrap(), 3);
        let told: Vec<_> = first.try_iter().collect();
        assert_eq!(
            told,
            [Captured { id: 2 }, Captured { id: 3 }],
            "from its subscription on"
        );
        assert_eq!(lock(&buffer.told).len(), 1, "the one gone is forgotten");
        // Saving, taking and clearing tell nothing.
        buffer.save(None, |_, _| Ok(())).unwrap();
        buffer.add(&capture(4), 5).unwrap();
        buffer.take(Some(4)).unwrap();
        buffer.clear();
        assert_eq!(first.try_iter().collect::<Vec<_>>(), [Captured { id: 4 }]);
    }
}
