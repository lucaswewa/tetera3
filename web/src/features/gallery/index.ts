/**
 * The Gallery tab (P1.27): the datasets the store holds, as cards, a page at a time, filtered by
 * their card type, to select, view, download and delete, over P1.19's `gallery` Thing. The tab's
 * view, `src/views/Gallery.vue`, shows `GalleryPage`, the dataset viewed named by its path
 * (P4.09). Its viewer shows a picture, frames or a deep-zoom picture (`../viewer`), in its looks,
 * and can fill the screen.
 */
export { default as GalleryPage } from './GalleryPage.vue'
export { default as GalleryCard } from './GalleryCard.vue'
export { default as ImageViewer } from './ImageViewer.vue'
export { AHEAD, FramesAhead, type FrameFetch } from './ahead'
export {
  actionInput,
  elapsedOf,
  formatTime,
  sinceStart,
  summaryOf,
  type BulkAction,
  type Card,
  type CardType,
  type Changed,
  type Deleted,
  type Details,
  type Entry,
  type FrameItem,
  type Kind,
  type Listed,
} from './cards'
export { useGallery, type Gallery, type GalleryNotice } from './gallery'
export { useFullScreen, type FullScreen } from './fullscreen'
export { GALLERY_ICONS } from './icons'
export {
  AS_IT_IS,
  LEAST_LOOK,
  LOOKS,
  MOST_LOOK,
  asItIs,
  filterOf,
  lookOf,
  type Looks,
} from './looks'
export { PER_PAGE, pageCount, pageList, showing, type PageItem, type PerPage } from './pages'
export { SECONDS, usePlayback } from './playback'
export {
  DEFAULT_PREFERENCES,
  PREFERENCES_KEY,
  readPreferences,
  useGalleryPreferences,
  type GalleryPreferences,
} from './preferences'
export { toRgba, type FrameShape, type PixelFormat } from './raw'
export { REREAD_EVERY, Rereader } from './reread'
