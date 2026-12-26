/**
 * The status indicator (P1.21): the microscope's health at the rail's foot, over P1.18's `status`
 * Thing, with its details on a click: its devices, its computer's disk, memory and GPU, and its
 * extensions (P2.18). P1.11's shell finds `StatusIndicator.vue` by its path and draws it; the
 * About tab shows the devices from the same store.
 */
export { default as LevelIcon } from './LevelIcon.vue'
export { default as StatusDetails } from './StatusDetails.vue'
export { default as StatusIndicator } from './StatusIndicator.vue'
export { STATUS_ICONS } from './icons'
export {
  CHECKS,
  LEVELS,
  LOOKS,
  ROLES,
  clockTime,
  readStatus,
  said,
  why,
  type Check,
  type DeviceHealth,
  type ExtensionsHealth,
  type HostCheck,
  type JobSummary,
  type Level,
  type LockStatus,
  type Look,
  type Role,
  type Shown,
  type Status,
} from './levels'
export { EVERY, STALE, useInstrumentStatus, useStatusStore } from './status'
