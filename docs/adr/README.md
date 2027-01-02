# Decision records

Only for decisions that are hard to undo (ADR-0001). Each number is assigned to its phase in the specs, so that parallel phases never take the same one; the index is updated at each checkpoint.

| ADR | Decision | Phase | Status |
|---|---|---|---|
| [0001](0001-decisions-and-the-delivery-process.md) | Decisions and the delivery process | P0.01 | Accepted |
| [0002](0002-windows-only-one-machine-and-stand-ins.md) | Windows only, one machine, and the devices' stand-ins | P0.01 | Accepted |
| [0003](0003-porting-and-openflexure-as-reference.md) | Porting from Tetera and microscope, and OpenFlexure as a reference only | P0.01 | Accepted |
| [0004](0004-crates-layers-and-phase-ownership.md) | Crates, layers and phase ownership | P0.01 | Accepted |
| [0005](0005-units-coordinates-and-the-clock.md) | Units, coordinates and the clock | P0.02 | Accepted |
| [0006](0006-the-frame-model-and-its-pool.md) | The frame model and its pool | P0.02 | Accepted |
| [0007](0007-the-app-its-stack-tokens-and-components.md) | The app: its stack, tokens and components | P0.03 | Accepted; amended for P1.10, after P1.30, and by P4.00, for OpenSeadragon |
| [0008](0008-the-hardware-abstraction-layer-its-shared-rules-and-the-camera.md) | The hardware abstraction layer: its shared rules, and the camera | P0.08 | Accepted; amended after wave 2, by P0.14, after P2.03, and by P2.27 |
| [0009](0009-nodes-ports-and-recipes.md) | Nodes, ports and recipes | P0.09 | Accepted; amended by P0.14 |
| [0010](0010-datasets-and-the-gallerys-model.md) | Datasets and the Gallery's model | P0.10 | Accepted; amended by P4.11, for the extension API's 1.1.0 |
| [0011](0011-server-described-ui-and-settings.md) | Server-described UI and settings | P0.11 | Accepted; amended by P0.14 |
| [0012](0012-jobs-and-the-instrument-lock.md) | Jobs and the instrument lock | P0.12 | Accepted; amended for P1.06 and P1.08 |
| [0013](0013-the-extension-api-and-its-registries.md) | The extension API and its registries | P0.13 | Accepted; amended for P0.14 and 1.0.0-alpha.2, and after P2.23 |
| [0014](0014-workflows.md) | Workflows | P0.13 | Accepted; amended for P0.14, and by P4.11, for the extension API's 1.1.0; its consequences gained P4.08's, after M4's wave 3 |
| [0015](0015-assembly-and-wiring.md) | Assembly and wiring | P1.00 | Accepted; amended for P1.08, after wave 1, for P1.15 and P1.18, for the stage's frame, and for P1.22 and P1.24; for M2, after P2.21, and after P2.15; by P3.00, for M3; and by P4.00, for M4 |
| [0016](0016-the-simulator.md) | The simulator | P1.01, with P1.02, P1.13 and P1.22 | Accepted; amended by P1.22; by P3.08, for the calibration conditions, decisions 31 to 43; and by P3.13, for the simulator's light, decisions 44 to 47 |
| [0017](0017-compute-backends-and-cuda-on-windows.md) | Compute backends, and CUDA on Windows | P1.03 | Accepted; amended after P1.10's fix for the crash at start |
| [0018](0018-jpeg-encoding.md) | JPEG encoding | P1.05 | Accepted |
| [0019](0019-datasets-on-disk.md) | Datasets on disk | P1.07 | Accepted; amended for 1.0.0-alpha.2, by P1.07 after it, and by P4.11, for the extension API's 1.1.0 |
| [0020](0020-the-pipeline-engine.md) | The pipeline engine | P1.08 | Accepted |
| [0021](0021-thing-names-and-api-conventions.md) | Thing names and API conventions | P1.09 | Accepted |
| [0022](0022-the-apps-client-and-its-generated-types.md) | The app's client and its generated types | P1.10 | Accepted; amended by P3.15, for each Thing's socket |
| [0023](0023-the-preview-path.md) | The preview path | P1.15 | Accepted; amended after P2.24 |
| [0024](0024-the-stage-illumination-and-objective-in-the-hal.md) | The stage, illumination and objective in the HAL | P0.08b | Accepted; amended by P0.14 and P2.28 |
| [0025](0025-genicam-cameras-one-core-over-each-vendors-sdk.md) | GenICam cameras: one core over each vendor's SDK | P2.03 | Accepted; amended after P2.04 and P2.05, and by P2.27 |
| [0026](0026-the-grblhal-driver-its-links-its-protocol-and-its-stand-ins.md) | The grblHAL driver: its links, its protocol and its stand-ins | P2.06 | Accepted; amended by P2.07, after P0.06's session on grblHAL's simulator, and by P2.28 |
| [0027](0027-shared-memory-on-windows.md) | Shared memory on Windows | P2.08 | Accepted |
| [0028](0028-packages-the-tetx-its-manifest-and-installing-one.md) | Packages: the `.tetx`, its manifest, and installing one | P2.09 | Accepted; amended after P2.23 |
| [0029](0029-the-rust-abi.md) | The Rust ABI | P2.10, with P2.10b and P2.12 | Accepted; amended by P2.10b and P2.12, after P2.25 and P2.23, by P2.27, and by P4.11, for the extension API's 1.1.0 |
| [0030](0030-python-extensions-uv-the-worker-and-its-protocol.md) | Python extensions: uv, the worker and its protocol | P2.11, with P2.11b and P2.12b | Accepted; amended after P2.23, and by P4.11, for the extension API's 1.1.0 |
| [0031](0031-the-windows-service.md) | The Windows service | P2.15 | Accepted |
| [0032](0032-power-and-the-hosts-health-on-windows.md) | Power and the host's health on Windows | P2.16 | Accepted |
| [0033](0033-the-labs-network.md) | The lab's network | P2.21 | Accepted |
| [0034](0034-a-node-in-the-live-view.md) | A node in the live view | P2.24 | Accepted |
| [0035](0035-the-extension-api-1-0.md) | The extension API 1.0 | P2.23 | Accepted; amended by P2.23, after its merge, by P2.27, and by P4.11, for the extension API's 1.1.0 |
| 0036 | The Tucsen driver | P2.01 | Not written: P2.01 waits for the MIChrome 20 |
| [0037](0037-devices-from-libraries.md) | Devices from libraries | P2.25 | Accepted; amended after P2.23, and by P2.27 |
| [0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md) | The camera's contract, as a real camera keeps it | P2.27 | Accepted |
| [0039](0039-calibration-what-is-measured-where-it-is-kept-and-who-reads-it.md) | Calibration: what is measured, where it is kept, and who reads it | P3.00 | Accepted |
| [0040](0040-image-registration-and-sharpness.md) | Image registration and sharpness | P3.01 | Accepted |
| [0041](0041-the-camera-stage-mapping.md) | The camera–stage mapping | P3.02 | Accepted |
| [0042](0042-autofocus-and-z-stacks.md) | Autofocus and z-stacks | P3.03 | Accepted; amended by P4.10, after Checkpoint D, for the sweep's pace |
| [0043](0043-camera-calibration-and-background-detection.md) | Camera calibration and background detection | P3.04 | Accepted |
| [0044](0044-the-stage-measured.md) | The stage measured | P3.05 | Accepted |
| [0045](0045-darks-flats-and-calibration-sets.md) | Darks, flats and calibration sets | P3.06 | Accepted; amended by P3.14, for the flat's third place, decisions 21 and 22 |
| [0046](0046-the-isp.md) | The ISP | P3.07 | Accepted |
| [0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md) | Artifacts in parts, and the extension API at 1.1 | P4.11 | Accepted; amends ADR-0010, 0014, 0019, 0029, 0030 and 0035 |
| [0048](0048-scan-plans.md) | Scan plans | P4.01 | Accepted |
| [0049](0049-stitching.md) | Stitching | P4.03 | Accepted |
| [0050](0050-sequences.md) | Sequences | P4.06 | Accepted |
| [0051](0051-the-scan-engine.md) | The scan engine | P4.02 | Accepted |
| [0052](0052-deep-zoom-the-pyramid-and-the-stitched-image.md) | Deep zoom: the pyramid and the stitched image | P4.04 | Accepted |
