/**
 * The sign-in's own icon: Material Symbols' `logout`, outlined at weight 300 as the registry's are
 * (ADR-0007), read by its `readSvg`. It is this feature's alone, so it is kept here, as the
 * Gallery's are (P1.27), not in `src/ui/icons.ts`, which a kickoff may move it to.
 */
import logout from '@material-symbols/svg-300/outlined/logout.svg?raw'
import { readSvg, type Drawing } from '../../ui/icons'

/** The sign-out's icon. */
export const SIGN_OUT_ICON: Drawing = readSvg(logout)
