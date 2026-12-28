# ADR-0039: Calibration: what is measured, where it is kept, and who reads it

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.00

## Context

- **M3 calibrates the instrument** ([m3.md](../phases/m3.md)):
  - the camera–stage mapping (P3.02), autofocus (P3.03), the camera's calibration and the background (P3.04), and the stage's range, middle, z direction and backlash (P3.05);
  - darks, flats and the colour correction, which the ISP applies to the live view (P3.06, P3.07);
  - a wizard that runs them in order (P3.09), and Settings' parts for each (P3.12), which must show what each found, and whether it must be done again.
- **Workflows are how anything drives the instrument** (ADR-0014). Each is registered by a provider, run as a job under the instrument's lock, and served as a Thing of its own, by its ID. Its Thing has its settings as properties, its panel, and `run`, and nothing else (ADR-0021, P1.09's workflow Things).
- **The settings store keeps settings by owner** (ADR-0011; P1.18's files, in `tetera-api-system`): versioned JSON, one file an owner, in the data root's `settings` folder. The `settings` Thing reads any owner's, and writes only the app's own, `app` and `app.…`; every other owner's are written by its own Thing, as only that Thing can check them (P1.18).
- **What a calibration changes in a device is the device's own setting,** written through its Thing and checked there: the stage's `axis_inverted` and `backlash_steps`, which the `stage` Thing keeps for the owner `stage`; and its origin, `set_zero_position`, which isn't kept (P1.17).
- **Tetera kept calibration sets** in SQLite, by objective and version, the masters beside them as files, and served them through a `calibration` Thing of its own (Tetera's ADR-0023). microscope kept its mapping as a JSON file, and served it through its mapping Thing, as OpenFlexure does.
- **The phases that make the calibrations run side by side** (m3.md's waves 1 and 2), and later milestones read what they find: M4's scans the mapping, the stage's range and the background; its stitching the mapping.

So four questions: where each calibration's result is kept, how the app reads it, how a result that no longer fits is known, and how a result that belongs in a device's settings gets there.

## Decision

### A calibration's result is a record in the settings store

1. **What each calibration finds is a record,** kept in the settings store under an owner of its own:

   | Owner | What it holds | Written by |
   |---|---|---|
   | `calibration.camera_stage_mapping` | The image-to-stage matrix, and what it was measured with | P3.02's `camera_stage_mapping` |
   | `calibration.stage` | Each axis's ends and travel, the middle, the backlash, the z direction, the parasitic z | P3.05's workflows |
   | `calibration.camera` | The exposure and gain settled on, and what each step of the camera's calibration gave | P3.04's `camera_calibration` |
   | `calibration.background` | The empty view's colour statistics | P3.04's `background_detection` |
   | `calibration.sets` | The calibration sets' index: each set's versions and parts, and where their masters are | P3.06's and P3.07's workflows |

2. **Its workflow writes it once a run succeeds,** whole, in one write. A run that fails or is cancelled leaves the record as it was. Nothing else writes it: no Thing does, and the `settings` Thing refuses to, as it refuses every owner but the app's.
3. **Its types and its keeping are in `tetera-calibration`,** at layer 2: `Record`, with its owner and its version, and `load`, `save` and `forget`. Each calibration's record is a module of its phase's: `mapping` (P3.02), `stage` (P3.05), `camera` and `background` (P3.04). So later milestones' workflows read them without depending on the workflows that write them. The calibration sets are `tetera-store`'s (P3.06), and keep their index through the same `Record`.
4. **A record whose version its reader doesn't know is taken as missing,** and said so in the log. A calibration is quick to run again, so records aren't migrated. A phase that changes its record's shape bumps its version.
5. **The masters are files,** not records: each calibration set's darks and flat in the data root's `calibration\<set>\<version>\` (P3.06). The index is written after the files, so that a stop between the two leaves files unused, never an index without its files.

### The app reads them through the `settings` Thing

6. **The app reads each record as any owner's settings:** `settings`'s `read`, with the record's owner. No Thing serves calibrations, and no workflow's Thing grows an action beyond `run`.
7. **The app knows a record has changed** from its own run of the workflow: it reads the record again once the run's job ends. The `settings` Thing says `changed` only for its own writes, so another window learns of a calibration when it next reads.
8. **Each record's rustdoc is its schema for the app,** as its JSON. The app's phases write its type by hand, beside the code that reads it, and their end-to-end tests read records the server wrote, so a change of shape shows.

### A record knows what it was measured with

9. **Each record carries its `Setup`:** the camera's model and serial number, its mode, format, binning and frame size, and the objective in place, if the instrument has a turret. One measured with another setup is **stale**:
   - its readers take it as missing;
   - the wizard asks for it again;
   - Settings says so, beside it.

   The mapping's arithmetic scales from its setup to the camera's binning and region now, where the setup differs only in those (P3.02).

### What belongs in a device's settings is the user's to apply

10. **A workflow never writes another owner's settings.** Where a calibration finds what a device keeps, its record says it, and the app writes it through the device's Thing, checked there, with the user's word:
    - the z direction, as `stage`'s `axis_inverted.z`, from `calibration.stage`;
    - the backlash, as `stage`'s `backlash_steps`;
    - the middle, as the origin, by `stage`'s `set_zero_position` once `recentre` has moved there.

### The ISP applies the current calibration set to the live view

11. **`tetera_nodes_isp::Isp`,** made by the assembly over the calibration sets, puts the ISP's corrections into P1.14's preview recipe, through `Isp::preview(recipe, shape)`, for each preview session's shape: its format, region, binning and size. The server's recipe maker and the `preview` Thing's, with a node in the live view (ADR-0034), both build on it.
12. **Each correction's step reads the current set as it runs,** so that a master taken applies from the next frame, with no new recipe. A correction is on while its part is in the current set.
13. **A correction never fails a frame:** where nothing fits it, it passes the frame through. The live view takes a failure for its node's, and takes the node out (ADR-0034).
14. **Captures stay raw,** as the camera gave them (ADR-0010). Naming in a capture the calibration set it was taken under, and correcting its own previews, wait for a phase that needs them.

## Consequences

- **The phases that calibrate don't wait for each other's APIs:** each writes its own record, and P3.04's camera calibration runs P3.06's `flat` and P3.07's `white_balance` by their IDs, through `Context::run`.
- **No new Thing, and no API crate,** for calibration. The app's types for the records aren't generated: a record's shape is checked by the end-to-end tests that read it, not by the compiler.
- **A calibration can't be forgotten from the app** in M3: it is run again. `forget` is there for a workflow that needs it.
- **Moving the camera to another mode makes the mapping stale** only where the scaling can't follow, as the mode's pixels differ.
- **The settings store holds every calibration but its masters,** so its folder is the instrument's calibration, with the `calibration` folder beside it. Copying the two copies it.
- **Captures say nothing of their calibration yet** (14).

## Alternatives considered

- **A `calibration` Thing, as Tetera's,** serving every record and the sets. A Thing of its own needs an API crate, or a module in another's, which every calibrating phase would edit; and the workflows would wait for it.
- **Each record as read-only settings of its workflow's Thing,** as OpenFlexure's mapping serves its matrix. A workflow's settings are its runs' inputs, kept for `workflow.<id>`; mixing a result in would make every run's settings carry it, and `tetera-api-core` would have to honour `readOnly`.
- **Calibration sets in SQLite,** as Tetera's: a second store for what the settings store already keeps by owner, versioned and written whole, and a Thing to serve it.
- **The workflows writing the devices' settings themselves,** the z direction and the backlash. They would bypass the device's Thing, which checks them and holds them in memory: the stage's frame would go on counting the old way until a restart.
- **A record migrated across versions,** as device settings are (ADR-0011). A calibration takes a minute to run again, and a migration's mistakes would be quiet ones.
