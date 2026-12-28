// The cameras of Checkpoint B's first two steps (P2.19), as their steps and the baseline start
// them: each with the configuration in configs/ that names its devices, its device's settings,
// written before it is made, and the variable without which its tests are skipped, as its
// driver's own tests are. A device is used by one process at a time: each camera's tests run one
// after another, in one file, and the baseline is run alone.
import { join } from 'node:path'
import type { Camera } from './camera.js'

/** Basler's emulated camera, by pylon's emulator: only with TETERA_PYLON=1, as P2.04's tests. */
export const BASLER: Camera = {
  name: 'Basler’s emulated camera',
  slug: 'basler',
  config: 'basler-emulated.toml',
  // The emulator's first camera, by its serial and its kind, as P2.04's server test names it: so
  // that no other camera pylon lists, a Basler camera attached or one through another GenTL
  // producer, is opened in its place.
  settings: { values: { serial: '0815-0000', device_class: 'BaslerCamEmu' } },
  // Its test pattern is the same at any exposure: halved, or doubled from a short one.
  next: (exposure) => (exposure >= 20 ? exposure / 2 : exposure * 2),
  brightens: false,
  skip:
    process.env.TETERA_PYLON === '1'
      ? undefined
      : 'pylon’s emulator is opened only with TETERA_PYLON=1, as P2.04’s tests are',
  environment: { PYLON_CAMEMU: '2' },
}

/** The Camera Simulator TL's own transport layer, beside Vimba X's others. */
const SIMULATOR = join(
  process.env.VIMBA_X_HOME ?? 'C:\\Program Files\\Allied Vision\\Vimba X',
  'cti',
  'VimbaCameraSimulatorTL.cti',
)

/** Vimba X's simulated camera: only with TETERA_VIMBA=1, as P2.05's tests on the simulator. */
export const VIMBA_SIMULATED: Camera = {
  name: 'Vimba X’s simulated camera',
  slug: 'vimba-simulated',
  config: 'allied-vision-simulated.toml',
  // `DEV_Cam1` through the simulator's transport layer alone, so that a real camera attached is
  // never opened in its place (P2.05).
  settings: { values: { serial: 'DEV_Cam1', transport_layers: SIMULATOR } },
  // Its test pattern is the same at any exposure, which it takes its time over: halved, so that
  // its frames come sooner, or doubled from a short one.
  next: (exposure) => (exposure >= 20 ? exposure / 2 : exposure * 2),
  brightens: false,
  skip:
    process.env.TETERA_VIMBA === '1'
      ? undefined
      : 'Vimba X’s simulator is opened only with TETERA_VIMBA=1, as P2.05’s tests are',
}

/** The Alvium's Vimba X ID, as P2.26's tests take it: none, and its tests are skipped. */
const ALVIUM_ID = process.env.TETERA_VIMBA_CAMERA?.trim() ?? ''

/**
 * The Alvium 1800 U-507m on USB, which takes the MIChrome 20's place in M2: only when
 * TETERA_VIMBA_CAMERA names it by its Vimba X ID, as P2.26's tests take it, through the transport
 * layers VmbC.xml names. Its image brightens and darkens with its exposure, as the simulators'
 * test patterns don't, so the room it sees must be lit.
 */
export const ALVIUM: Camera = {
  name: 'the Alvium 1800 U-507m',
  slug: 'alvium',
  config: 'allied-vision-alvium.toml',
  settings: { values: { serial: ALVIUM_ID, transport_layers: '' } },
  // A quarter of the light where the image is bright, else four times it, to 200 ms at most.
  next: (exposure, brightness) => (brightness > 128 ? exposure / 4 : Math.min(exposure * 4, 200)),
  brightens: true,
  skip:
    ALVIUM_ID === ''
      ? 'the Alvium is opened only when TETERA_VIMBA_CAMERA names it, by its Vimba X ID'
      : undefined,
}
