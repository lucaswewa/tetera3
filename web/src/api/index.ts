/**
 * The app's client of the service (P1.10, ADR-0022). Pages use the stores and composables;
 * the rest is here for what they don't cover, and for tests.
 */
export {
  API_ROOT,
  Client,
  FIRST_RETRY,
  LINGER,
  LONGEST_RETRY,
  OCTET_STREAM,
  STEADY,
  TIME_LIMIT,
  TOKEN_CHECK,
  filenameOf,
  type Bytes,
  type ClientOptions,
  type Opener,
  type RequestInit_,
  type RequestOptions,
  type SignedIn,
  type SocketLike,
  type StreamListener,
  type StreamOptions,
} from './client'
export {
  CONTACT_LIMIT,
  Connection,
  FIRST_CONTACT_RETRY,
  HEARTBEAT,
  HEARTBEAT_LIMIT,
  LONGEST_CONTACT_RETRY,
  LOST_AFTER,
  shownState,
  type ConnectionState,
  type Descriptions,
  type ShownState,
} from './connection'
export {
  ApiError,
  BUSY_TITLE,
  CANCELLED_TITLE,
  REASONS,
  fieldName,
  messageOf,
  type ApiErrorKind,
  type Reason,
  type RefusedField,
} from './errors'
export {
  FRAMES_LINGER,
  MAX_FPS,
  frameCounts,
  watchFrames,
  type FrameCounts,
  type FrameOptions,
  type FrameState,
  type FrameViewer,
} from './frames'
export { SAVE_KEPT, saveFile, useDownloads, useImageSource } from './fetched'
export { BinaryStream, POLICY_VIOLATION, type BinaryListener, type BinaryState } from './binary'
export {
  ENDS,
  FIRST_POLL,
  GROWTH,
  Invocation,
  LONGEST_POLL,
  finish,
  type FollowOptions,
  type InvocationRecord,
  type InvocationStatus,
  type InvocationSummary,
} from './invocation'
export {
  AFTER_EVENT,
  EVERY,
  LiveThing,
  SETTLE,
  STALE,
  type PropertyState,
  type ThingEvent,
} from './live'
export {
  CLIENT,
  provideClient,
  useClient,
  useConnectionStore,
  useEvents,
  useProperty,
  useThing,
  useThingsStore,
  type FollowedProperty,
} from './store'
export type {
  ActionAffordance,
  DataSchema,
  EventAffordance,
  Form,
  Link,
  PropertyAffordance,
  SecurityScheme,
  ThingDescription,
} from './td'
export { ConsumedThing, consume, type ObserveOptions, type RunOptions } from './thing'
export { ThingSocket, type Followed, type SocketHost, type SocketListener } from './socket'
export {
  TOKEN_KEY,
  Token,
  asksForToken,
  tokenOf,
  type Asked,
  type TokenOptions,
  type TokenStorage,
} from './token'
export {
  TypedThing,
  type ActionName,
  type Api,
  type DataOf,
  type EventName,
  type Generated,
  type InputOf,
  type OutputOf,
  type PropertyName,
  type ResettableName,
  type ThingName,
  type ValueOf,
  type WritableName,
} from './typed'
