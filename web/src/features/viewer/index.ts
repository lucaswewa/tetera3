/**
 * The deep-zoom viewer (P4.09): a picture too large to fetch whole, such as P4.04's stitched
 * image, shown on OpenSeadragon from its DZI descriptor and the tiles beside it, each fetched by
 * the app's client as the view wants it. The Gallery's viewer shows it for a card whose type's
 * viewer is deep zoom (ADR-0010), with the same buttons and keys as any other picture.
 */
export { default as DeepZoom } from './DeepZoom.vue'
export {
  AT_ONCE,
  COARSEST,
  LET_GO,
  ON_THEIR_WAY,
  SQUARES,
  TILE_TIMEOUT,
  openDeepZoom,
  turns,
  type DeepZoomView,
  type Size,
  type Told,
  type Ways,
} from './deepZoom'
export {
  DEEP_ZOOM,
  readDescriptor,
  tileUrl,
  tilesFolder,
  topLevel,
  type Descriptor,
} from './descriptor'
