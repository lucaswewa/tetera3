// Checkpoint B's first step (P2.19): Basler's emulated camera, live. The server started with
// configs/basler-emulated.toml's devices and PYLON_CAMEMU=2, as the script starts it, and the
// device's settings naming the emulator's kind of camera, `BaslerCamEmu`, so that a Basler camera
// attached is never opened in its place (P2.04): the View tab shows it live; on Control its
// exposure changes and the frames follow; a capture appears in the Gallery. By pointer, by
// keyboard alone, and Control's look in both themes. Only with TETERA_PYLON=1, as P2.04's own
// tests on the emulator run, which the gates don't set.
import { cameraStep } from './camera.js'
import { BASLER } from './cameras.js'

cameraStep(1, BASLER)
