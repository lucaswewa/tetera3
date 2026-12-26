/**
 * Settings › Extensions (P2.17): the packages installed, each one's state and why; a `.tetx`
 * uploaded, replaced or removed; what the next start will do, with power's restart offered; and
 * the live view's node, chosen and cleared. The section is P1.28's Settings tab's; its models are
 * pure, and tested without a page.
 */
export { default as ExtensionsSettings } from './ExtensionsSettings.vue'
export {
  ACTIONS,
  CHANGE_LABELS,
  EVERY,
  EXTENSIONS,
  KINDS,
  PACKAGE,
  PERMISSIONS,
  PROVIDES,
  bySaid,
  changesOf,
  kindOf,
  rowsOf,
  startSaid,
  type About,
  type Change,
  type Does,
  type Installed,
  type Kind,
  type Manifest,
  type Pending,
  type Permission,
  type Planned,
  type Provides,
  type RestartReason,
  type Row,
  type Start,
  type Upload,
} from './extensions'
export {
  PREVIEW,
  choiceKey,
  formOf,
  parametersFrom,
  parametersOf,
  parametersSaid,
  problemsOf,
  startingValues,
  type LiveNode,
  type LiveNodeError,
  type Offered,
  type Parameter,
  type Plain,
  type Problem,
  type Values,
} from './live-node'
export {
  guardOf,
  isUploaded,
  packagesUrl,
  sizeSaid,
  tooLarge,
  uploadPackage,
  type PackageFile,
  type Uploaded,
} from './package'
export {
  POWER,
  RESTART,
  offerOf,
  restartService,
  type Offer,
  type Outcome,
  type PowerActions,
  type Restarted,
} from './restart'
