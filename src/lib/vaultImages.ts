import { api } from "$lib/api";
import { NoteImages } from "$lib/noteImages";

/** The open vault's images, for every editor in the page. Locking reloads the page. */
export const vaultImages = new NoteImages({ info: api.imageInfo, bytes: api.readImage });
