# ADR-0047: Artifacts in parts, and the extension API at 1.1

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.11
- **Amends:** ADR-0010, ADR-0014, ADR-0019, ADR-0029, ADR-0030 and ADR-0035, as decision 22 says.

## Context

- **ADR-0010 left large artifacts to M4.** A deep-zoom pyramid (M4) or a volume (M5) can't be handed over as one buffer of bytes, and would need "a writer of their own, added to the contract when M4 needs one". `Artifact` and `NewArtifact` are exhaustive structs, frozen for 1.x (ADR-0035), so a parted artifact can't be said by a new field of either.
- **P4.04's stitch writes a deep-zoom image:** a descriptor, `mosaic.dzi`, and its tiles, `mosaic_files/<level>/<column>_<row>.jpeg`, tens of thousands of them for a large scan. microscope's `dzi.rs` gives each file, its path and its bytes, to whatever the caller gives, the descriptor last. P4.00's kickoff gives deep zoom no route of its own: a viewer given `…/artifacts/mosaic.dzi`, the card's link, finds `…/artifacts/mosaic_files/12/3_4.jpeg` beside it.
- **The ports:**
  - **microscope's stitch** wrote its files into `stitched.partial`, removed first, and renamed it `stitched` at the end, an old `stitched` taken away;
  - **Tetera's `ArtifactWriter`** wrote a pyramid a region at a time, its memory bounded. It put the artifact in its index first, so that a crash left a trace to clear. Finished, it wrote the pyramid's description; dropped unfinished, it left nothing.
- **What the store keeps on disk** (ADR-0019): each artifact a file in the dataset's `artifacts\`, its record a line of `artifacts.jsonl`. Each file is synced as it is written. Recovery keeps each artifact whose record is whole and whose file is there at its size, and takes away whatever else is in `artifacts\`.
- **A workflow's category** (ADR-0014) is capture, scan, calibration or focus. A workflow that makes a dataset from others, such as a stitch or M5's analyses, is none of them. `Category` is `#[non_exhaustive]`, and `Category::ALL` a slice, so that a 1.x can add one (ADR-0035, decision 6).
- **The extension API is 1.0.0,** frozen for 1.x (ADR-0035). A 1.x adds provided methods, variants of `#[non_exhaustive]` enums, and calls that only a library asking for that 1.x makes. A 1.x host sends a library nothing its range's lowest version lacks.

## Decision

### An artifact in parts

1. **`DatasetWriter::attach_parts(NewArtifact)` begins an artifact in parts,** and gives its writer, a `PartsWriter`:
   - **`part(name, bytes)`** writes one part;
   - **`finish(bytes)`** makes the artifact, its own bytes given then, as `Parts`: the artifact, its parts' folder, and their count and bytes;
   - **`abandon()`** leaves nothing of it, and so does dropping its writer unfinished.

   It ends once. After it ends, or once its dataset's writer has ended, it refuses everything.

   *Why its own bytes at the finish:* deep zoom writes its descriptor last, as microscope's `dzi.rs` does, and a pyramid's descriptor may say what only its parts settle.
2. **The artifact is checked as `attach` checks one,** when it is begun: its name, media type, summary and frame. It may not be a thumbnail, which is attached whole. Its name is reserved from then, so no other artifact may take it meanwhile.
3. **Each part is named by a relative path,** its file names joined by `/`, such as `mosaic_files/12/3_4.jpeg`:
   - **2 to 16 file names,** each checked as an artifact's name is (`check_file_name`), at most 255 characters in all: `name::check_part_name`;
   - **every part of an artifact is in one folder of its own,** the first file name of its first part. A part in another folder is refused, naming the artifact's;
   - **each folder is spelled as the parts before it spell it,** case and all: `mosaic_files/A/1.jpeg` after `mosaic_files/a/0.jpeg` is refused, naming the spelling. On disk the two would be one folder, and in a ZIP two, so their names would differ between the store, the routes and the ZIP.
4. **A name is the dataset's once,** as Windows compares names, case ignored:
   - **a folder** is no artifact's name, its own artifact's included, and no other artifact's folder;
   - **an artifact's name** is no other artifact's name nor any artifact's folder;
   - **a part** is not written twice, and is no other part's folder: `a/b` and `a/b/c` can't both be parts.

   An artifact being written counts from the moment it takes a name: its own name from `attach_parts`, its folder from its first part. So two artifacts can't both get a name and clash at their finishes. Each name is then a file or a folder in the dataset's `artifacts\`, a path in its ZIP and a route, and none is a prefix of another's.
5. **The dataset's own writes go on meanwhile:** frames, artifacts whole and other artifacts in parts, from any thread. A part tells no change. The finish tells one, `Updated`, as `attach` does: the dataset then counts the artifact once, and its bytes its own and its parts'.
6. **The dataset's writer and its artifacts in parts:**
   - its `finish` is refused while one is being written, naming it: "finish it or abandon it first". The dataset is then still open;
   - its `abandon`, and dropping it, abandon each one, which refuses everything from then on;
   - a part, a finish or a new artifact in parts is refused once the dataset's writer has ended.
7. **Two records, each `#[non_exhaustive]` and made by its `new`:** `Parts`, an artifact's parts, with the artifact, its folder, and its parts' count and bytes; and `Part`, a part's name and bytes. `Artifact` stays as it is. An artifact in parts is an artifact like any other, so its `bytes` and `sha256` are its own bytes', the descriptor's.

### Reading them back

8. **`DatasetReader` gains three methods:**
   - **`parts()`:** the dataset's artifacts in parts, in the order they were finished;
   - **`artifact_parts(id, from, count)`:** artifact `id`'s parts, in the order they were written, from part `from`, at most `count`, as frames are paged. None past the last, and none for an artifact attached whole;
   - **`artifact_part(id, name)`:** a part's bytes.

   A part is found by its name, case ignored, without reading every part's record, as a viewer asks for hundreds at once. A name that isn't one of the artifact's parts, including one that isn't a part's name at all, is not found. A reader sees the dataset as it was when it was opened (ADR-0010), so an artifact finished after that isn't among its parts.
9. **Default bodies, so that every implementation builds as it is:**
   - `attach_parts` refuses (`invalid_argument`), saying the store keeps no artifact in parts, and to attach it whole;
   - `artifact_part` refuses (`not_found`), saying the same;
   - `artifact_parts` gives none for an artifact of the dataset, and refuses one that isn't (`not_found`);
   - `parts()` gives none.

   *Why the lists give none:* a store that keeps no parts holds none. Its readers still give a gallery and a ZIP, and the routes' readers in tests still build and serve as before.
10. **The contract suite checks it,** on the memory store and on disk:
    - a parted artifact written and read back, beside the dataset's other writes;
    - its names refused: a bad name, a part twice, a folder or a name another's, a part in another folder;
    - its ends: refused after its finish, abandoned with its dataset, the dataset's finish refused while it is open, and nothing left of an artifact abandoned or dropped;
    - what a reader sees of it, and what isn't there.

    A flawed store breaks each of these, and the check that guards it catches it.

### On disk

11. **The folder:**

    ```text
    <dataset ID>\
      artifacts.jsonl                 each artifact's record; one in parts with its parts', "parts"
      artifacts\<name>                each artifact's own bytes
      artifacts\<folder>\…            an artifact's parts, each at its name, and .parts.jsonl
      artifacts\.partial-<ID>\…       an artifact being written in parts
    ```

    - **Written into a partial folder,** `artifacts\.partial-<artifact ID>\`, as microscope's stitch was. Its name begins with a dot, which no artifact's name or folder may, so it is never anything's.
    - **Each part is a file at its name,** made only if none is there, and not synced. Syncing each of a pyramid's tiles took 1.7 ms against 0.3 ms unsynced, for 30 KB files on this laptop: five times as long for every tile.
    - **The finish, in order:**
      1. `.parts.jsonl` is written into the folder and synced: each part's name and bytes, a line each, in the order written;
      2. the folder is renamed `artifacts\<folder>`;
      3. the artifact's own file is made and synced;
      4. its record is appended to `artifacts.jsonl` and synced, with `"parts": {"folder", "count", "bytes"}` beside the artifact's fields, which a reader of `Artifact` lets through;
      5. the dataset's record is committed and the change told.

      A step that fails undoes those before it, the folder renamed back. The artifact can then be finished again or abandoned.
    - **Abandoned,** or left behind by its dataset's writer's end, its partial folder is removed.

    *Why a list in the folder:* paging the parts in the order written, and recovery's check, need each part's name and bytes. `.parts.jsonl` can be no part's name, as it begins with a dot, and it moves with the folder in one rename.
12. **Recovery.** A dataset left being written keeps an artifact in parts only if its record is whole, its own file is there at its size, and its folder holds its record's count of parts, each at the size its `.parts.jsonl` says. Otherwise the artifact is dropped, as one whole is. Then every entry in `artifacts\` that no kept artifact names, as its file or its folder, is taken away, a partial folder among them. The dataset's bytes count the parts kept.
13. **A reader on disk:**
    - finds an artifact's parts by its record's `parts`;
    - lists them from `.parts.jsonl`'s lines, as it pages frames;
    - opens a part's file by its name once the name is checked. It doesn't read the part's size from the list, as that would read every part's record. A part damaged since it was written is read as it is.
14. **Deleting a dataset** takes its parts with its folder, as it takes everything else.

### The routes and the ZIP

15. **Each part is served beside its artifact:** `GET /api/v1/captures/{id}/artifacts/{name}`.
    - **A name without a slash is an artifact's,** whatever its case, as it was.
    - **A name with slashes is a part's.** Its first file name is the folder of one of the dataset's artifacts in parts, found case ignored. A viewer given `…/artifacts/mosaic.dzi` finds `…/artifacts/mosaic_files/12/3_4.jpeg`.
    - **It is kept by the browser,** `immutable`, as a finished artifact's parts never change.
    - **Its media type is its extension's:** `jpg` and `jpeg` `image/jpeg`, `png` `image/png`, `webp` `image/webp`, `tif` and `tiff` `image/tiff`, `json` `application/json`, `xml` and `dzi` `application/xml`, `csv` `text/csv` and `txt` `text/plain`, case ignored. Anything else is `application/octet-stream`. With `nosniff`, as every answer has.
    - **A part that isn't there is a 404, as a problem,** as an artifact that isn't there is. So is a name that climbs, or isn't a part's.
16. **A dataset's ZIP holds each artifact's parts after it,** at `artifacts/<part name>`, in the order written, each stored with its artifact's time. So a dataset's ZIP is the same bytes each time. Its `metadata.json` gains `parts`, the dataset's `Parts`, with `"parts": []` for a dataset with none, and stays format 1: a field added, as ADR-0019's formats allow. The `metadata` route gives the same.

### A category for processing

17. **`Category::Process`:** a workflow that makes a dataset from others, such as a stitch or M5's analyses. It is `process`, and last in `Category::ALL`, so a scan's choice doesn't list it. The app lists no categories.

### The extension API at 1.1.0

18. **The version is 1.1.0,** with its history in `version.rs`. An extension built against it asks for `^1.1`, `version::compatible()`, as `About::new` and the kit's `new` write it. A 1.0 host refuses that range, naming both versions, before anything else of the extension is read (ADR-0035, decisions 1 and 8).
    - **What 1.1 adds:** the parts (decisions 1 to 9) and `Category::Process`, re-exported where the API re-exports the data and workflow APIs. These are additions alone, as ADR-0035's decision 3 allows. No item's signature changes, and a 1.0 extension builds and loads as it did.
    - **Its samples ask for `^1.1`,** as the kit's `new` writes them, which its test compares byte for byte. The fixtures that ask for `^1.0` keep asking, and load: a 1.0 manifest is in range.

### ABI 1's calls

19. **A run gains these calls,** added to ABI 1's `call` JSON:

    | Call | Fields | Bytes | Answer |
    |---|---|---|---|
    | `writer.attach_parts` | `writer`, `artifact` | | `{"parts"}`, its number |
    | `parts.part` | `parts`, `name` | the part's, given | `null` |
    | `parts.finish` | `parts` | the artifact's own, given | `Parts` |
    | `parts.abandon` | `parts` | | `null` |
    | `parts.drop` | `parts` | | `null`, told as its proxy drops |
    | `reader.parts` | `reader` | | `[Parts]` |
    | `reader.artifact_parts` | `reader`, `id`, `from`, `count` | | `[Part]` |
    | `reader.artifact_part` | `reader`, `id`, `name` | the part's, lent | `null` |

    - **A library built against 1.1's glue makes them,** and asks for `^1.1`. One built against 1.0 has no such calls, so it never makes them, and the host answers its calls as it did. No table, layout, number or Rust signature changes.
    - **The host holds each artifact in parts by its number,** as it holds a run's writers and readers. What the run leaves is dropped as `work` returns, the artifacts in parts first, so each is abandoned before its dataset's writer drops.
    - **None needs the `instrument` permission:** they are the store's, as a run's other calls of its datasets are.

### The Python protocol's calls

20. **A Python workflow's instrument gains these calls,** as the protocol is the host's own and changes with it (ADR-0035, decision 11):

    | `call` | Fields | The host answers `done` with |
    |---|---|---|
    | `attach_parts` | `name`; `kind`, an `ArtifactKind`; `media_type`; `summary?`; `frame?` | `{"parts"}`, the artifact's number |
    | `part` | `parts`; `name`; `data`, the part's bytes in base64 | `null` |
    | `finish_parts` | `parts`; `data`, the artifact's own bytes in base64 | `{"id", "dataset", "name", "folder", "count", "bytes"}` |
    | `abandon_parts` | `parts` | `null` |
    | `parts_of` | `dataset`, its ID; `artifact`, its name; `from?`; `count?` | `[{"name", "bytes"}]`, in the order written, at most 10,000 a call |
    | `read_part` | `dataset`; `artifact`; `name` | `{"data"}`, the part's bytes in base64 |

    - **`attach_parts` begins the dataset** that `dataset` said, if no frame has yet. A dataset begun so holds no frames, as a stitch's mosaic needs none.
    - **The SDK's `Instrument.attach_parts(...)` gives a `Parts`:** `part(name, data)`, `finish(data)`, giving a `Parted`, and `abandon()`, used with `with`, which abandons it unless it finished. `Instrument.parts_of(dataset, artifact)` and `read_part(dataset, artifact, name)` read them back, from any dataset of the store.
    - **Bytes cross in base64,** in the message, as frames cross in mappings (ADR-0030, rule 42). So a part from Python, or read by it, is at most 8 MiB, within a message's 16 MiB once in base64. A larger one is refused, saying so.
    - **An artifact in parts that the run leaves open is abandoned** as the run ends, before its dataset is finished or abandoned (ADR-0030, rule 43). An artifact is kept only once it is finished.

### What it leaves

21. **For later phases:**
    - **P4.04's stitch** writes its pyramid through `attach_parts`, and registers `stitch` in `Category::Process`;
    - **a part's own media type,** if a format's parts need one their extensions don't say: a field of `Part`, or a method beside `part`, in a 1.x;
    - **a sync of every part at the finish,** if a power cut must never cost a finished pyramid a tile. A tile not yet on the disk is lost to a power cut (decision 11). The pyramid is made again from its scan.

### The ADRs it amends

22. **Their text stays as it was.** Each gains an Amended line naming this ADR:
    - **ADR-0010:** the writer of large artifacts it left to M4 is `attach_parts` and its `PartsWriter`; `DatasetReader` reads their parts (decisions 1 to 10).
    - **ADR-0014:** a workflow's category may be `process` (decision 17).
    - **ADR-0019:** the dataset's folder holds artifacts in parts, written into a partial folder and renamed at the finish, and recovery keeps or drops each whole (decisions 11 to 14).
    - **ADR-0029:** a run's calls gain those of the parts, which only a library asking for `^1.1` makes (decision 19).
    - **ADR-0030:** a Python workflow's instrument gains those of the parts, and `attach_parts` may begin a dataset with no frames (decision 20).
    - **ADR-0035:** the API is 1.1.0, and an extension built against it asks for `^1.1` (decision 18).

## Consequences

- **Gains:**
  - a deep-zoom pyramid is written a tile at a time, never held whole in memory, and read back a tile at a time;
  - a viewer finds a pyramid's tiles beside its descriptor, with no route of its own;
  - a crash leaves no half artifact, on disk or in a ZIP;
  - a Rust extension, a library and a Python module write and read parts as a built-in does;
  - processing has a category of its own.
- **Costs:**
  - **The parts' bytes aren't synced** one by one. A power cut soon after a finish can leave a part's file at its size but not its bytes. Recovery checks sizes, and a reader reads a part as it is (decision 13);
  - **a parted artifact's names are held in memory** while it is written, to refuse one twice, and on disk its list, to write at the finish: about 110 bytes a part, 3 MB for a 25,000-tile pyramid;
  - **a parts writer of the disk store locks its dataset's writer** for each part, so parts and frames are written one at a time;
  - **parts from Python cross in base64,** a third larger, at most 8 MiB each;
  - **every extension built against 1.1 asks for `^1.1`,** and a 1.0 host refuses it, even one that uses nothing 1.1 adds: Cargo's rule for a range.
- **To watch:**
  - a dataset whose artifacts' parts are many is listed and zipped by its parts' list: a ZIP of a 25,000-tile pyramid holds 25,000 entries more, and its writer holds the ZIP's directory in memory until it ends, about 300 bytes an entry;
  - **a store implemented outside the workspace** builds, but refuses parts until it keeps them. The suite's new checks fail on it then, as they should.

## Alternatives considered

- **A field of `Artifact` or `NewArtifact` for the parts:** both are exhaustive and frozen for 1.x. A record beside them is an addition.
- **The folder named at `attach_parts`:** the spec's call takes the artifact alone, and the parts' names give the folder, which deep zoom's files already name.
- **Any folder for any part:** a route would have to find a part's artifact by its every folder, and recovery would keep folders of many owners. One folder each keeps a part one path from its artifact.
- **One file of every part, with its index:** a ZIP or a tar inside the dataset. Each part would be a seek, never a file, and the routes would read the index first. Files in a folder are what microscope and the ZIP already have.
- **Syncing each part:** five times as long for each tile (decision 11).
- **The parts in a SQLite table:** every tile through the store's lock and its one connection, and the dataset's files no longer its truth (ADR-0019).
- **Lists that refuse in their default bodies,** as the spec first had all of them: a store without parts couldn't be zipped. Giving none is true of such a store.
- **The parts' bytes from Python through a mapping,** as frames cross: a second question to the host for each part, for bytes that are mostly small.
