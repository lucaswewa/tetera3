// Checkpoint B's second step (P2.19): Allied Vision's cameras, live, through Vimba X. First its
// simulated camera, with configs/allied-vision-simulated.toml's devices, the device's settings
// naming `DEV_Cam1` and the Camera Simulator TL alone, so that a real camera attached is never
// opened in its place (P2.05): only with TETERA_VIMBA=1, as P2.05's tests on the simulator run.
// Then the Alvium 1800 U-507m on USB, which takes the MIChrome 20's place in M2, with
// configs/allied-vision-alvium.toml's devices and the camera that TETERA_VIMBA_CAMERA names by its
// Vimba X ID, as P2.26's tests take it, through the transport layers VmbC.xml names: only when the
// variable is set. Its image brightens and darkens with its exposure, as the simulator's test
// pattern doesn't, so the room it sees must be lit. Each the same: the View tab shows it live; on
// Control its exposure changes and the frames follow; a capture appears in the Gallery. By
// pointer, by keyboard alone, and Control's look in both themes. The two are in one file, so that
// they run one after the other, each on a service of its own.
import { cameraStep } from './camera.js'
import { ALVIUM, VIMBA_SIMULATED } from './cameras.js'

cameraStep(2, VIMBA_SIMULATED)
cameraStep(2, ALVIUM)
