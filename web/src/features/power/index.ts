/**
 * The Power tab (P2.18): restarting Tetera's service, rebooting the PC and shutting it down, over
 * P2.16's `power` Thing, each in two steps, asked then confirmed; and a restart followed until the
 * service is back.
 */
export { default as PowerPage } from './PowerPage.vue'
export {
  ACTIONS,
  LOCK_SAID,
  RESTARTS,
  WORDS,
  askPower,
  confirmPower,
  done,
  readActions,
  refusal,
  refusedForJob,
  said,
  secondsLeft,
  sentenceOf,
  wentAway,
  wordsOf,
  type ActionInfo,
  type ActionWords,
  type Asking,
  type End,
  type Power,
  type PowerAction,
  type PowerActions,
  type PowerOutcome,
  type PowerRequest,
} from './power'
export {
  EVERY,
  LATE,
  restartSaid,
  useRestart,
  type Following,
  type Phase,
  type Restart,
} from './restart'
