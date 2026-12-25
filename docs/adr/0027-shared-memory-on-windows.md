# ADR-0027: Shared memory on Windows

- **Status:** Accepted
- **Date:** 2026-12-24
- **Phase:** P2.08

## Context

Python extensions run in worker processes (P2.11, P2.11b), which take frames from the server and give frames back. A full frame of the MIChrome 20, 5,472 × 3,648 samples of 16 bits, is 39.9 MB: too much to write through a pipe at each step. So frames cross in shared memory, and the protocol's messages carry only where they are and what they hold.

Tetera did this on Linux, under WSL (its ADR-0028). Its `tetera-shm` made segments in `/dev/shm` through `rustix`, their memory taken when they were made, so that the server was never killed by SIGBUS for a page that wasn't there. The Rust side copied in and out, and never lent a reference. Python mapped a segment as a NumPy array, read-only for an input. A server that was killed left its segments' names, and their memory, until the machine restarted, so the next one cleared those of dead processes as it started. Each worker kept at most eight segments from call to call.

Tetera3 runs on Windows alone. Its Python workers open a mapping by name, with `mmap.mmap(-1, length, tagname=name)` (P2.08's spec). P2.11b needs a job object so that no worker outlives the server, and `tetera-ext-python` may have no unsafe code, so the job is made here too.

## Decision

### A named file mapping in the paging file

- **The host makes each mapping** with `CreateFileMappingW` on the paging file, mapped to read and write, through `windows-sys`. Its memory is committed when it is made, so a machine without enough says so then, with why, and never when a page is touched.
- **Its name is `Local\tetera-<pid>-<n>`,** in the session's namespace: the host's process number, and a number it never uses twice.
  - A name that is taken already is passed over: by the mapping of a dead server of the same number that one of its workers still holds, or by another kind of object. Windows opens a mapping that has the name, rather than making one, and says so, and that mapping is never the host's to use.
  - It tries 1,000 names before it gives up.
- **Whole pages.** Windows maps a view in whole pages, and lets one run on to the end of a mapping's last page. So the host rounds each mapping up to whole pages of 4,096 bytes, and a view past its end is refused exactly: `ERROR_ACCESS_DENIED`, which Python raises as `PermissionError`.
- **A worker opens one by its name and length alone,** with `OpenFileMappingW` and `MapViewOfFile` (`Mapping::open`), or in Python with `mmap.mmap(-1, length, tagname=name)`. An input is opened with `access=mmap.ACCESS_READ`, which Windows maps read-only, so a write to it faults. The name and the frame's layout travel in the protocol's messages (P2.11), never in the mapping.
- **Python's call opens or makes.** On a name that has gone, it makes a new mapping of zeros, and doesn't say so. So the host holds a region until its worker has answered.
- **No child inherits a handle,** which would keep a mapping after both sides let go: mappings are made and opened without security attributes.
- **Copies only.** As in Tetera, the Rust side copies samples of `u8`, `u16` and `f32` in and out, and never lends a reference into a mapping, which another process may write at any time.
  - A copy past the end is refused, and copies nothing.
  - A copy into a view to read is refused before it is tried.
- **A mapping goes with its last handle and view.** Its name goes with its last handle, and its memory once no view is left either. The host's handle and view go when its `Mapping` drops. A worker's go when the worker lets go of them or dies, as Windows closes a dead process's handles and views. So nothing is left mapped once both sides have let go or died, however they end, and there is nothing to clear as the server starts.

### A ring of regions for the frames in flight

- **A `Ring` lends at most a given number of regions,** each a mapping of its own. As in Tetera, a worker has a ring of its own, so that its mappings go with it.
- **`take` gives the smallest kept region that holds the bytes.**
  - If none does, it makes a new mapping.
  - Once the ring has all the regions it may, the new mapping takes the place of the smallest kept one, whose memory goes first.
  - With every region held, `take` is `Busy` and never waits, as the frame pool is (ADR-0006).
- **A region is held until it drops, and no other take gets it meanwhile.** Released, it keeps its mapping and its bytes for the next take. It isn't zeroed, as the message says what its samples are.
- **A region that a worker might still write is given up** (`Region::discard`): one whose answer never came, say. Its mapping goes once the worker lets go of it too, and the ring makes another in its place.
- **A region holds the bytes it was taken for.** Copies past them are refused, though its mapping may be larger. A worker opens it for as many, or for its capacity.
- **A region's `capacity` is its mapping's whole pages,** the same each time it is taken. A worker that keeps its view of a region from frame to frame, as P2.11's does, opens it for these, so that the view holds whatever the region is taken for next.
- **`Ring::gone` names each mapping the ring lets go, once:** a kept one whose place a larger mapping took, and one given up. A worker that keeps its views may still have it open, so the host tells the worker to let it go too (P2.11b). The names wait in the ring until it is asked. What goes as the ring itself drops is never named, as a worker's ring drops as the worker ends.

### The workers' job object

- **A `Job` is a job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`,** made without a name or security attributes. So no other process can open it, and no child inherits its handle: the handle is the host's alone.
- **Each worker's `std::process::Child` is assigned to it** as soon as it is spawned (`Job::assign`). Every process the worker starts after that is in the job too, and can't break away from it.
- **When the job drops,** or the host ends without dropping it, Windows closes the host's handle to it and ends every process in it at once, with exit code 0. So no worker outlives the server, however the server ends.
- **The job nests** in one the server may be in already, such as a terminal's or a test runner's: Windows has nested jobs since Windows 8.

## Consequences

- **On the laptop** (an i7-12700H with 16 GB, other sessions building), the example `frames` moves a full frame of 16-bit samples:
  - through two new regions, in 31–33 ms: 13–14 ms to write it, and 17–19 ms to read the answer back, as each page is touched for the first time;
  - through the same two, released and taken again, in 10–11 ms.
  - So the ring keeps its regions. A worker opens a region in under 0.1 ms, and starting a worker process takes 15–30 ms. P2.08's notes have the runs.
- **A server that is killed leaves nothing behind:** no names, no memory, and no workers. Tetera's `clear_dead` has nothing to clear, and is gone.
- **A worker can't crash the server by cutting a mapping short,** as one could cut a segment short on Linux: a section can't be made shorter once it is made. A worker could open again to write a region it was given to read, as its process may, but the host only copies samples out, and any bytes are a sample.
- **Each region takes its memory for as long as it lives,** held or kept. It counts against the commit limit, the memory and the paging file together, rather than against `/dev/shm`'s half of the memory. A ring of eight regions of 40 MB takes 320 MB for each worker.
- **A worker that keeps a region's view keeps its memory** after the host has let go of it. So a region given up, or one whose place a larger mapping took, costs its memory twice until the worker lets go, which the host asks it to do once `gone` names the mapping.
- **The Windows service runs in session 0,** where `Local\` is the global namespace. Its workers run there too, so they find its mappings. A process in another session doesn't.
- **A worker runs outside the job until `assign` returns,** a few microseconds after it is spawned. A host killed in between leaves that worker behind. So a worker ends when its standard input closes (P2.11's loop), and starts no process before its first message.
- **A worker the job ends has exit code 0,** as one that ends of itself has. P2.11b knows which it is, as it dropped the job.
- **Unsafe code is in `tetera-shm` alone,** each block with its `// SAFETY:` comment. `tetera-ext-python` needs none.

## Alternatives considered

- **Unnamed sections, their handles duplicated into the worker:** no name to be taken or left behind. But Python's `mmap` maps a section by name, not by handle, and the spec gives the worker a name.
- **`Global\` names:** outside session 0, a process needs `SeCreateGlobalPrivilege` to make one, and nothing here crosses sessions.
- **One large mapping, cut into regions by offset:** one name for every frame in flight. But no region could be given up, or grown, alone, without the rest being mapped again in every worker.
- **Mappings of files** in `C:\ProgramData\Tetera`: they would outlive a killed server, on disk, and need clearing again, for nothing the paging file doesn't give.
- **A crate that wraps file mappings:** unsafe code and dependencies of its own, for a few hundred lines over `windows-sys`, which the lock had already.
- **Ending the workers in the host's `Drop`, or through a console's process group:** neither ends a worker when the server is killed.
- **Spawning a worker suspended (`CREATE_SUSPENDED`), then assigning and resuming it:** it closes the window before `assign`. But a host killed in that window leaves a suspended worker that nothing ends, which is worse than one that ends when its standard input closes.
- **`PROC_THREAD_ATTRIBUTE_JOB_LIST`,** which puts a child in the job from its first instruction: std gives it through `CommandExt::raw_attribute`, which is still unstable in Rust 1.100. It is the way to close the window once that is stable.
- **`JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION`,** which keeps a crash dialog from holding a crashed worker. On the laptop, a worker that crashed ended at once either way, so no test can tell the difference. It is one flag to add if a dialog ever holds a worker.
