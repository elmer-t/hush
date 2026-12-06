// Tauri doesn't have a Node.js server to do proper SSR
// so we use adapter-static with a fallback to index.html to put the site in SPA mode
// See: https://svelte.dev/docs/kit/single-page-apps
// See: https://v2.tauri.app/start/frontend/sveltekit/ for more info
import adapter from "@sveltejs/adapter-static";
import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

/**
 * Puts every component's styles in the `components` cascade layer (#254), so a stylesheet
 * outside any layer (a custom theme) wins over them without `!important`. Svelte scopes
 * `.row` to `.row.svelte-<hash>`, which a plain `.row` rule could otherwise never beat.
 * The layer order (`app`, then `components`) is declared in `static/layers.css`.
 */
const componentLayer = {
  name: "component-layer",
  style: ({ content }) => ({ code: `@layer components {${content}}` }),
};

/** @type {import('@sveltejs/kit').Config} */
const config = {
  preprocess: [vitePreprocess(), componentLayer],
  kit: {
    adapter: adapter({
      fallback: "index.html",
    }),
  },
};

export default config;
