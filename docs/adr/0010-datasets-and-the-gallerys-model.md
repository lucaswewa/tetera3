# ADR-0010: Datasets and the Gallery's model

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.10
- **Amended:** 2026-12-31, by P4.11, for the extension API's 1.1.0. The writer of large artifacts that this ADR left to M4 is `DatasetWriter::attach_parts` and its `PartsWriter`, and `DatasetReader` reads their parts back: `parts`, `artifact_parts` and `artifact_part`. Each has a default body, so a store built against 1.0 builds as it is ([ADR-0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md), decisions 1 to 10).

## Context

Everything Tetera3 keeps is a dataset: a capture, a burst, a z-stack, a scan, a timelapse, and the results processing makes from them. Workflows write them (P1.24, M3, M4), the store keeps them on disk (P1.07), the `gallery` Thing lists them (P1.19), and the Gallery tab shows each as a card (P1.27). Extensions add workflows from M2, and their datasets need cards too, without a change to the app.

Tetera kept datasets as OME-Zarr folders with a SQLite index, a free-text kind, and only finished datasets listed: a dataset dropped unfinished left nothing. microscope kept each capture as a JPEG with a JSON sidecar of how it was taken (its ADR-0025), and its gallery built each card in code, one provider per card type (its ADR-0026). OpenFlexure keeps an unfinished scan, and P1.07 must too.

This crate is a contract at layer 1. P1.07's store and every workflow are written against it, and the datasets written in M1 must still read in M6, so its records are hard to change.

## Decision

- **Projects and datasets.** A project is a named folder of datasets. A dataset has a **kind**, one of six: capture (one frame), burst, stack, scan, sequence, and result (made from another dataset, its *source*). Its **state** is writing, complete or incomplete.
- **A dataset is listed from the moment it is begun,** writing, so the Gallery shows a scan as it runs. It ends complete when its writer finishes it, and **incomplete** when its writer abandons it with a reason, is dropped, or the service stops. An incomplete dataset keeps what was written, as OpenFlexure keeps an unfinished scan.
- **A dataset's frames share one shape:** a pixel format, as the camera gave it (raw Bayer, grey or RGB, 8 or 16 bits), and a size. A dataset of artifacts alone, such as a result that is a table, has none. Frames are read back packed, without the pool's row padding.
- **A frame's record** is kept beside its own metadata (`FrameMeta`, ADR-0006: its device, exposure, gain, region, binning, and its times on both clocks):
  - the camera: its device ID, its name and model, and its other settings by name;
  - the stage's position; the objective (name, magnification, NA, pixel size); each light (on, level, flash);
  - its **place**: its number in a burst, its plane in a stack, its site in a scan, its point in a sequence, or several at once, as a scan of stacks has a site and a plane. Each kind takes its own places, and no two frames of a dataset share one;
  - a name, whether its times were estimated by the host, and, for a simulated frame, what decided it.
- **The devices are recorded without `tetera-hal`.** The data API and the HAL are both layer-1 contracts, written at once, with no edge between them (ADR-0004). A record names a device by the `Id<Device>` from `tetera-core` that the HAL gives each device it opens, and keeps its settings as named JSON values, as the driver reports them. A workflow (P0.13) turns the HAL's values into a record as it writes. So a dataset reads back the same however the HAL's types change later.
- **The traits.**
  - `Store`: make or find projects; begin a dataset; list datasets newest first, in pages of 1 to 500, filtered by kind and project, with the total; get one; read one; delete one; subscribe to changes.
  - `DatasetWriter`: write a frame with its record, attach an artifact, finish or abandon. It ends once; after that it refuses everything.
  - `DatasetReader`: the dataset and what it was begun with, its frames' records in pages, a frame's pixels, its artifacts and their bytes.
- **The store's rules,** which every store keeps:
  - times come from the store's `Clock`;
  - a refused frame or artifact changes nothing;
  - a dataset being written, or one whose result is, is not deleted: that is refused as busy; deleting a dataset deletes its results;
  - a reader sees its dataset as it was when it was opened, while it is written too;
  - each change (created, updated, finished, deleted) is told to every subscriber, in order, before the call that made it returns.
- **Artifacts** are files of known kinds kept with a dataset: thumbnail, preview, image, pyramid, volume, table, annotations, report, other. Each has a file name unique in its dataset, a media type, the frame it is of if any, its size and its SHA-256. A dataset has one thumbnail at most.
- **Names** follow Windows: a project's and an artifact's are a folder's and a file's (letters, digits, spaces, dots, dashes, underscores; not a device's name such as `CON`; unique whatever their case), and a dataset's are shown only, as its folder is named by its ID.
- **Card types are data:** a name, a title, an icon, the kinds it shows (and the workflow, if only one workflow's), its fields, actions and downloads, and its viewer. A field's value comes from the dataset or its first frame's record, which the dataset carries; an action is a Thing's action, invoked with the dataset's ID; a download is the whole dataset, its records, a frame, or an artifact by name. The Gallery picks a card type for the dataset's workflow first, then one for its kind, then the kind's standard one. A card says when its dataset is being written or incomplete.
- **The contract suite** is public: `contract::all(make)` and a function for each of its checks, run on a store made with a `ManualClock`. `MemoryStore`, in this crate, passes it, and P1.07's store must; stores flawed on purpose fail it.

## Consequences

- A store never drops a dataset silently. A dataset left writing by a crash is the on-disk store's to mark incomplete when it next opens (P1.07); the suite can't check that, as it doesn't restart a store.
- A reader of a dataset being written must see its frames so far, so the store on disk keeps each frame's record as it is written, not only at the end. That is also what lets a crash leave an incomplete dataset that reads.
- Card types can come from any workflow or extension, in Rust or Python, as JSON (P0.13, M2), and the app draws them all one way (P1.27).
- A new kind of dataset, or of artifact, changes the contract (plan §7.5). Artifact kinds are `#[non_exhaustive]`, so one can be added in a minor version; dataset kinds are not, as each takes its own places.
- Large structured artifacts, such as a deep-zoom pyramid (M4) or a volume (M5), can't be handed over as one buffer of bytes. They will need a writer of their own, added to the contract when M4 needs one.
- Lists are paged by offset, so a dataset begun while someone pages can shift a page by one. The Gallery re-reads on each change.

## Alternatives considered

- **A free-text kind, as Tetera's.** Extensions could name their own kinds, but nothing could check a frame's place against its kind, and the Gallery's filter would grow without bound. A card type for one workflow's datasets gives extensions their own cards instead.
- **Only finished datasets listed, as Tetera's.** Simpler for the store, but the Gallery couldn't show a scan in progress, and a cancelled burst would leave nothing, where P1.24 must keep it incomplete.
- **Cards built in code for each kind, as microscope's.** Each new kind would change the gallery, and a Python extension couldn't add one.
- **Records using the HAL's own types.** Typed, but it would tie this contract to `tetera-hal` and every recorded dataset to the HAL's version.
- **Paging by a cursor.** Steady while datasets are added, but the Gallery shows pages, and the total (P1.19, P1.27).
