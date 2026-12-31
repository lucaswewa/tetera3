# ADR-0019: Datasets on disk

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.07
- **Amended:** 2026-12-22, by P0.01, for the extension API's `1.0.0-alpha.2`. The data API refuses the device names newer Windows keeps, as this store does, so every store refuses the same names.
- **Amended:** 2026-12-22, by P1.07, after `1.0.0-alpha.2`. The store leaves the device names to the data API's check, and its own copy of the newer ones goes.
- **Amended:** 2026-12-31, by P4.11, for the extension API's 1.1.0. A dataset's `artifacts\` holds artifacts in parts, each in a folder of its own. Each is written into `artifacts\.partial-<ID>\` and renamed at its finish, with its parts' list, `.parts.jsonl`; its parts aren't synced one by one. Recovery keeps or drops each whole, and the dataset's bytes count its parts ([ADR-0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md), decisions 11 to 14).

## Context

ADR-0010 set the data API:
- projects of datasets, each written frame by frame and read back;
- a dataset listed from the moment it is begun;
- one whose writer is dropped, or whose service stops, kept incomplete with what was written.

`MemoryStore` keeps all this in memory. P1.07 keeps it on disk, in the data root's `datasets` (ADR-0015), where `tetera_store::open(folder, clock)` opens it. The gallery (P1.19) and the capture workflow (P1.24) build on it, and the datasets written in M1 must still read in M6.

Tetera kept each dataset as a folder under `projects\<project>\`: OME-Zarr v3 with OME-NGFF 0.5's metadata, a `metadata.json` and a JPEG thumbnail. Its index was in SQLite, in a `tetera.db` it shared with the jobs' history, and held the projects, the datasets and their files. A dataset was listed only once complete, and one left by a crash was removed when the store next opened. microscope kept each capture as files, an image and a JSON sidecar versioned by its `format`. The files were the truth, and there was no database (its ADR-0025).

This laptop has Windows' long paths off, and only an administrator can turn them on. The data root may be anywhere the owner puts it.

## Decision

### The store's folder

```text
datasets\                       the store's folder
  .tetera\                      the store's own
    store.lock                  locked while a store has the folder open
    index.db                    the index, with SQLite's -wal and -shm beside it
    trash\                      datasets being deleted
  <project>\                    a project, named as it is
    project.json                its record
    <dataset ID>\               a dataset, named by its ID
      metadata.json             its record, and what it was begun with
      frames.jsonl              each frame's entry, a line each, in order
      artifacts.jsonl           each artifact's record, a line each, in order
      artifacts\<name>          each artifact's bytes, a file named as it is
      image.ome.zarr\           its frames
```

- **A project is a folder, named as the project.** A folder already of its name, such as one made by hand, is taken as the project's when the project is made, and its files are kept.
- **The store's own files are in `.tetera`.** No project can take that name, as a project's name can't begin with a dot.
- **One store opens a folder at a time.** It holds `store.lock` locked, through the system's lock on the file, which goes with the process. A second store is refused as busy.

### A dataset's folder

- **It is named by the dataset's ID,** a UUID v7, so its folders sort as its datasets were begun. A dataset's name is only shown, so it may hold what a file's name can't.
- **`metadata.json`** is `{"format": 1, "dataset": …, "spec": …}`: its record and what it was begun with. It is written when the dataset is begun and when it ends.
- **`frames.jsonl`** holds each frame's `FrameEntry`: its index, the frame's own metadata and its record. It is a line of JSON each, appended in order and synced as each frame is written. So the folder holds each frame's record from the moment it is written, as ADR-0010's readers and recovery need.
- **`artifacts.jsonl`** holds each artifact's record, in the same way.
- **An artifact's bytes are a file of their own,** named as the artifact. It is made only if no file of its name is there, so none is ever written over.
- **A file is replaced whole:** written beside it, synced, then renamed over it. So `metadata.json`, `project.json` and the image's metadata hold the old or the new, never part.
- **Each record carries its `format`,** which changes only when a field's meaning does. A store refuses a format newer than its own, saying a newer Tetera made it.

### The image

- **OME-Zarr v3, with OME-NGFF 0.5's metadata,** in the group's `zarr.json`. It has one multiscale, named after the dataset, and one array, `0`.
  - Its axes are `t` (time), `c` (channel), and `y` and `x` (space).
  - `y` and `x` are in micrometres, scaled by the pixel size, when that is known. Otherwise they have no unit and a scale of 1.
- **The array is `[frames, channels, height, width]`,** with dimension names `t`, `c`, `y` and `x`.
  - It holds 8- or 16-bit unsigned samples, as the camera gave them, with a fill of 0.
  - Each chunk is one frame, `[1, C, H, W]`, compressed with zstd at level 3.
  - Frame `t`'s chunk is `0\c\<t>\0\0\0`, by zarr v3's default chunk keys.
- **What the camera gave is kept:**
  - A raw mosaic is one channel. Its Bayer pattern and significant bits are in the attributes, under `tetera`, as its `shape`: the data API's `FrameShape` as it serializes, in both the group's and the array's.
  - Grey is one channel.
  - RGB is three channels, kept as planes along `c`, and interleaved again when read.
- **Every frame goes along `t`, in the order written,** whatever its place. Its place, its plane, site or point, is in its entry.
- **Every chunk is stored, even all fill.** zarr leaves out a chunk that is all fill, and a black frame would read as missing.
- **The array grows as frames come.** It begins as long as the frames planned, else as the kind's most (a capture's one), else 0. It doubles when a frame comes past its end, and is cut to the frames written when the dataset ends.
  - Its metadata is replaced whole, as the dataset's files are. zarrs would write it in place, where a reader opening the array meanwhile could read it part written.

### The index

- **SQLite, in `.tetera\index.db`:** in WAL mode, with `synchronous = NORMAL` and foreign keys on. Its schema's version is in `user_version`, 1. A newer version is refused, as a format is.
- **What it holds:**
  - each project: its ID, its name (unique) and when it was made;
  - each dataset: its ID, project, kind, state, source and when it last changed, with its record and what it was begun with, as JSON;
  - indexes by project, kind, source and state.

  A list and a dataset's record need no folder read, nor does opening a reader. A list is one query, newest first by ID, filtered and paged, with the total.
- **One connection, under the store's lock,** so the store's own calls never wait on one another in SQLite.

### Writing

- **A frame is written in three steps:**
  1. its chunk is written and synced;
  2. its entry is appended to `frames.jsonl` and synced;
  3. the dataset's record is committed to the index, and the change told, under the store's lock.

  If a step fails, those before it are undone: the line cut back, the chunk erased. So a frame refused, or one that fails, changes nothing, as ADR-0010 says.
- **An artifact is written the same way:** its file made and synced, its record appended and synced, the record committed. The same undoing applies.
- **A frame's record is kept as JSON.** A record holding a number JSON can't hold, one that isn't finite, is refused.
- **A dataset ends once:** finished, abandoned, or its writer dropped. Then:
  1. its image is cut to its frames;
  2. `metadata.json` is written with the ended record;
  3. the record is committed;
  4. its files are let go. Windows moves no folder with a file open in it, and deleting moves it.

  If a step fails, the writer stays open, to be ended again, and dropping it tries again. Once `metadata.json` is written, though, it takes no more frames or artifacts: a store opened after a crash takes the dataset as that file says, and wouldn't count them.
- **`bytes` is the frames' packed bytes, uncompressed, and the artifacts' bytes,** as the data API counts them. What the folder takes on disk is less.

### Opening again

When the store opens, it empties the trash. Then it settles each dataset that the index has as being written, its service having stopped:
- **A dataset whose `metadata.json` says it ended is as that says.** It ended, but its last commit was lost or failed. Its writer took nothing more once it wrote that file, so the file counts everything.
- **Otherwise its folder is the truth:**
  - **Frames.** A frame is kept if its entry is a whole line, in its place, and its chunk is there. The first that isn't ends what is kept. The lines and chunks after it are taken away, and the image is cut to the frames kept.
  - **Artifacts.** Each is kept on its own, if its record is a whole line, of this dataset, and its file is there, of the size it records. None depends on another. The records are written again if any is dropped, and a file without a record kept is taken away.
  - **The record.** It is made again from what is kept: incomplete, as "the service stopped while it was being written", finished when it last changed.

  The index's record may be behind the folder, as its last commits before a power cut may be lost under `synchronous = NORMAL`, while each frame and artifact was synced before its writer returned.
- **A dataset whose folder is gone is kept,** incomplete, holding nothing, with its folder made again, empty.

### Reading

- **A reader holds the dataset's record as it was when it was opened,** and reads only what that record counts: the first entries, the first chunks, the first artifacts' records. A writer only appends, so they never change under it.
- **Files changed so that they don't hold what the record counts are damaged:** an entry missing, a chunk gone, an artifact's file of another size. Reading them is refused as an internal error, not read short.
- **A dataset deleted since its reader was opened is not found to it,** saying it was deleted. Its files are gone.

### Deleting

- **A dataset and its results are deleted together,** results first:
  1. each folder is moved to `.tetera\trash\<ID>`;
  2. the index's rows are removed in one transaction;
  3. each deletion is told;
  4. the trash is emptied of them.
- **A folder that can't be moved stops the delete,** as when a file in it is open in a viewer. The folders moved are put back, and the delete is refused as busy, changing nothing.
- **A folder left in the trash is removed when the store next opens.**

### Names

- **ADR-0010's rules, through the data API's checks.**
- **The store also refuses the device names that newer Windows keeps:** `COM0` and `LPT0`, and `COM` and `LPT` followed by `¹`, `²` or `³`, with or without an extension. The data API's check let these by, as its list was the older one and `char::is_alphanumeric` takes `¹`; since the extension API's 1.0.0-alpha.2 it refuses them too, and the store leaves them to it.

### Long paths

- **The store works past 260 characters with Windows' long paths off,** as on this laptop.
- **Rust's standard library handles them itself.** It adds `\\?\` to a path of 247 characters or more, so every file the store writes itself, and every chunk through zarrs, works at any length.
- **SQLite needs the prefix.** It refuses a plain path past 260 characters.
  - So the index is opened by its `\\?\` path, made from the absolute path (`\\?\UNC\` for a share), through SQLite's `win32-longpath` VFS.
  - SQLite's own `win32` VFS takes the prefix, but holds a path of at most 1,040 bytes: 260 characters of four bytes each, in UTF-8. Probed on this laptop, it opened one of 331 characters and refused one of 1,211.

## Consequences

- **A dataset's folder stands alone.** Copied anywhere, it holds its record, what it was begun with, each frame's entry and its image, which OME-Zarr readers open.
- **The index could be rebuilt from the folders,** and nothing does yet. A store whose index is lost opens with no projects or datasets, while their folders are still there.
- **Each frame costs two syncs,** its chunk and its line. A commit to the index isn't synced under `synchronous = NORMAL`. `cargo xtask perf` can measure what that costs at a camera's rate.
- **A stack's planes, a scan's sites and a sequence's points go along `t`.** A viewer finds each frame's place in its entry. An axis of their own, such as `z` for a stack, as Tetera had, is left for when a viewer needs one.
- **The data API's list of device names missed the newer ones,** so a store kept in memory took names this one refuses. That was a change to a contract (plan §7.5), made at the extension API's 1.0.0-alpha.2: every store now refuses the same names.
- **Datasets sort by their IDs,** which carry the system's wall time. `tetera-core` makes each later than every ID its process made before, so a list's order holds while the service runs, whatever the clock does. A wall clock stepped back between two runs would put the later run's datasets after the earlier's in a newest-first list.

## Alternatives considered

- **Tetera's: a dataset listed only once complete, and one left by a crash removed.** ADR-0010 keeps an incomplete dataset, and lists one from the moment it is begun.
- **The index as the truth, with the folder written at the end,** as Tetera wrote its `metadata.json`. A crash would lose every frame's record, and an incomplete dataset couldn't be read back.
- **Each frame's entry in the index alone.** The folder couldn't stand alone, and the index would grow with every frame of every dataset.
- **Projects under `projects\`, as Tetera had them.** The data root's `datasets` is the store's already (ADR-0015), so its projects are its folders, and the store's own are in `.tetera`.
- **Each frame a file of its own, such as a TIFF.** OME-Zarr is what Tetera wrote and what OME-NGFF tools read, and its chunks are files of their own all the same.
- **Syncing only when a dataset ends.** It is faster, but a crash could leave entries whose chunks were lost, and nothing recovered would be sure.
- **Turning on Windows' long paths.** It is a machine's setting, the owner's to change as an administrator, and the store needs no machine's setting to work.
- **A lock file made with `create_new`, or holding a process's ID.** One left by a crash would have to be found stale. The system's lock goes with its process.
