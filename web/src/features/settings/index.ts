/**
 * The Settings tab (P1.28): this browser's preferences, Display and Stage control, kept by the
 * stores that keep them for the tabs they change, and the microscope's settings, Stage, Camera,
 * Simulation and System, drawn from what the service serves. Each section is at
 * `#/settings/<id>`.
 */
export { default as SettingsPage } from './SettingsPage.vue'
export { ACCENT_GROUPS, ACCENT_LABELS, isAccent, labelOf, type AccentGroup } from './accents'
export {
  FIRST,
  GROUPS,
  SECTIONS,
  groupOf,
  listed,
  sectionNamed,
  type Group,
  type Keeper,
  type Section,
  type SectionId,
} from './sections'
export {
  EDIT_MEDIA,
  PICTURE_FILES,
  SAMPLE_IMAGE,
  isPictureInfo,
  pictureSaid,
  uploadHref,
  uploadPicture,
  uploadUrl,
  type PictureFile,
  type PictureInfo,
} from './upload'
