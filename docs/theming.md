# Theming

How Hush's look is built, for anyone restyling it: the tokens every visual value goes
through, the cascade layers, the `data-hush` hooks, and what CSS cannot reach. Built in #254.
To load a stylesheet of your own, see [Writing a theme](#writing-a-theme) (custom themes, #256).

## Writing a theme

A theme is one `.css` file. It can change anything CSS can reach: colours, fonts, sizes,
spacing, layout.

1. **Put the file in the themes folder**: `themes` beside Hush's `config.json`
   (`%APPDATA%\<Hush's folder>\themes` on Windows). Settings → General → Theme shows the
   path and has **Open themes folder**. **Create starter theme** writes `starter.css` there:
   every token below with its built-in value, light and dark, each commented out. As
   written it changes nothing.
2. **Choose it** under Settings → General → Theme → Custom theme. Hush applies it and asks
   **Keep this theme?** Answer within 15 seconds, or the theme is removed again: a theme
   that hides the question, or everything, undoes itself.
3. After editing the file, press **Reload**. The theme goes on trial again.

Rules for the file:

- A file name ending in `.css`, UTF-8 text, directly in the themes folder.
- Do not wrap your rules in `@layer`. Outside any layer they win over the app's own
  ([How a stylesheet wins](#how-a-stylesheet-wins)).
- Dark values go under `:root[data-theme="dark"]` ([Light and dark](#light-and-dark)).
  System / Light / Dark keeps working with a theme on top.
- Start with [tokens](#tokens); use the [hooks](#hooks) for structure.

### Fonts and images

A theme brings its own. Put the files in the themes folder, in a subfolder if you like, and
name them with a relative `url()`:

```
themes/
  ocean.css
  ocean/
    Inter.woff2
    paper.png
```

```css
@font-face {
  font-family: "Inter";
  src: url("ocean/Inter.woff2") format("woff2");
}
:root { --sans: "Inter", sans-serif; }
[data-hush="settings"] { background-image: url("ocean/paper.png"); }
```

When Hush reads the theme it puts each such file into the text as a `data:` URL. You can
also write `data:` URLs yourself.

- **File types:** woff2, woff, ttf, otf, png, jpg, jpeg, webp, gif, svg.
- **Paths:** relative to the themes folder, forward slashes, plain names. No `..`, no
  names starting with a dot, no `%20` or `?v=2`; quote a name with spaces
  (`url("ocean/My Font.woff2")`). A path Hush does not take is left as written and loads
  nothing.
- **Size:** the theme with its files embedded is at most 20 MB. A file takes a third more
  than its size on disk.
- Only `url()` is read. `@import` of another file does not work: put the rules in one file.

### Nothing is loaded from the internet

Hush loads no remote stylesheet, image or font for a theme: the page's policy blocks it. A rule such as `@import "https://fonts.example/css"` or
`url(https://…)` does nothing. When you choose a theme that has such URLs, the question
names the hosts so you know what to bring along as files. That is a search of the text,
which misses URLs written with CSS escapes; those are not loaded either. Scripts, `fetch`
and frames are blocked as well.

What a theme can still do is hide or imitate parts of Hush, warnings included. Use only
themes you wrote or have read.

Where a theme does not apply: the native title bar and dialogs, and a run started as
`hush.exe --safe-mode`. It does apply on the Unlock screen.

**Getting out of a broken theme:** wait 15 seconds if you have not kept it. If you have,
choose None under Custom theme. If the window is unusable, start Hush as
`hush.exe --safe-mode`: that run starts without the theme. The theme stays chosen, and
Settings says it was skipped; choose None there to stop using it, or the next normal start
applies it again. Deleting the file works too: Hush then starts without a theme and says so.

## How a stylesheet wins

Everything the app styles is in a cascade layer:

```css
@layer app, components;
```

- `app`: `src/app.css` (tokens, base elements, shared classes such as `.segmented`, `.chip`).
- `components`: each component's own styles. Svelte scopes them (`.row.svelte-abc123`).

A rule **outside any layer** beats every layered rule, whatever the specificity and whatever
the order. So a stylesheet added to the page without `@layer` restyles anything without
`!important`:

```css
[data-hush="note-row"] { border-radius: 0; }
```

Avoid `!important` in a theme. Between layers it works the other way round (an `!important`
rule in a layer beats an unlayered one), and the app uses none.

### The editor is the exception

CodeMirror adds its rules at runtime, outside any layer, scoped by a generated class:
`.ͼ1 .cm-content { … }`, two classes strong. Hush's editor themes (`editorTheme.ts`,
`livePreview.ts`) are added the same way. To change the editor:

- **Colours, fonts, sizes:** set the tokens. Every colour in the editor comes from one.
- **A property the editor's own rules do not set** (for example `font-family` on
  `.cm-content`): a plain rule works, `.cm-content { font-family: serif }`.
- **A property they do set:** match their strength with the hook in front,
  `[data-hush="editor"] .cm-editor .cm-line { padding: 0 40px }` (three classes).
  `[data-hush="editor"][data-mode="live"]` and `[data-mode="source"]` tell the two modes apart.

## Light and dark

`<html>` has `data-theme="light"` or `data-theme="dark"`: the scheme in use, after System is
resolved. Give dark values under `:root[data-theme="dark"]`. The native title bar and native
dialogs follow light / dark only; CSS cannot restyle them. The window's own background
(visible while the page loads, and at the edges while resizing) follows `--bg`.

## Tokens

All in `:root` in `src/app.css`. A colour token may hold any CSS colour (`#rgb`, `oklch()`,
`color-mix()`, a name). The graph and the diagrams draw from the same tokens.

### Surfaces and lines

| Token | Colours |
|---|---|
| `--bg` | The page behind everything, the top bar, the window background |
| `--panel` | Side panels, secondary diagram boxes |
| `--surface` | Inputs, cards, the diagram background |
| `--raised` | Menus, dialogs, popovers |
| `--code` | The Source editor's page, code blocks, inline code |
| `--seg` | The track of a segmented control |
| `--seg-shadow` | Shadow of its selected segment (a `box-shadow` value) |
| `--hover` | Hovered rows and buttons, the active line in Source |
| `--border` | Dividers, input and card borders |
| `--border-strong` | Borders that must stand out: focused inputs, table lines |
| `--scrim` | The veil behind a dialog |
| `--shadow` | Shadow of menus and dialogs (a `box-shadow` value) |

### Text

| Token | Colours |
|---|---|
| `--text` | Body text, the editor's text and cursor, graph labels |
| `--text-2` | Secondary text, diagram lines |
| `--muted` | Hints, counts, markdown markers, link edges in the graph |
| `--inverse-button` | The dark button on a light page (and the reverse) |

### Accent and state

| Token | Colours |
|---|---|
| `--accent` | Links, primary buttons, focus rings, tag nodes and meaning edges in the graph |
| `--accent-text` | Text on `--accent` |
| `--link-missing` | A link in a note to a note that does not exist. Keep it at 4.5:1 or more on `--bg`, `--surface`, `--code`, `--panel` and `--text-selection` |
| `--accent-soft` | Tinted backgrounds: chips, primary diagram boxes |
| `--accent-soft-text` | Text on `--accent-soft` |
| `--selection` | A selected row |
| `--selection-text` | Text of a selected row |
| `--text-selection` | Selected text, in the editor and everywhere else |
| `--selection-match` | Other occurrences of the selected word in the editor |
| `--ok` | Success, strong passphrase |
| `--warn` | Warnings (text and icons) |
| `--warn-soft` | Warning backgrounds, diagram notes |
| `--danger` | Errors, destructive buttons |
| `--danger-soft` | Error backgrounds |
| `--danger-text` | Text on `--danger` |
| `--mark` | A search or find match |
| `--mark-text` | Text of a match |
| `--mark-current` | The current find match |
| `--mark-current-text` | Text of the current match |
| `--highlight` | `==highlighted==` text in a note |
| `--highlight-text` | Its text |
| `--misspelled` | The wavy line under a misspelled word. On the current find match the line has `--mark-current-text` |
| `--callout-blue` | Info-type callouts |
| `--callout-purple` | Example-type callouts |

### Sets

| Token | Colours |
|---|---|
| `--vault-red`, `--vault-orange`, `--vault-amber`, `--vault-green`, `--vault-teal`, `--vault-blue`, `--vault-violet`, `--vault-pink` | The eight vault icon colours |
| `--syn-keyword`, `--syn-string`, `--syn-number`, `--syn-type`, `--syn-def` | Code in a fence: keywords, strings, numbers, types, definitions (comments use `--muted`) |
| `--graph-1` … `--graph-12` | Graph nodes, by folder, tag or topic. A value always gets the same slot |
| `--graph-none` | Graph nodes without a tag or topic, and notes that do not exist yet |

### Type

| Token | Sets |
|---|---|
| `--sans` | The interface font |
| `--serif` | The Live editor's font |
| `--mono` | The Source editor, code, paths, key hints |
| `--fs-2xs` (10.5px) | The smallest labels |
| `--fs-xs` (11px) | Key hints, section labels |
| `--fs-sm` (12px) | Secondary text, sizes and counts in rows |
| `--fs-md` (13px) | Most controls |
| `--fs-row` (13.5px) | Rows of the folder tree and the note lists |
| `--fs-base` (14px) | Body text of the interface, diagram labels |
| `--fs-lg` (15px), `--fs-xl` (17px), `--fs-2xl` (20px), `--fs-3xl` (22px), `--fs-4xl` (26px), `--fs-5xl` (28px) | Headings, from dialog titles up to the Unlock screen |
| `--editor-source-size`, `--editor-source-line` | Font size and line height in Source |
| `--editor-live-size`, `--editor-live-line` | Font size and line height in Live |
| `--editor-live-h1`, `--editor-live-h2`, `--editor-live-h3` | Heading sizes in Live (h4 to h6 are relative to the text) |
| `--reading-width` (72ch) | Widest the text column gets in reading mode (Ctrl+Shift+F). `ch` follows the editor's font, so Live's column is a bit wider than Source's |

Sizes written in `em` (inline code, sub and superscript) follow the text around them and
have no token.

### Corners

| Token | Rounds |
|---|---|
| `--radius-2xs` (2px) | Marks, resize handles |
| `--radius-xs` (3px) | Key hints, checkboxes |
| `--radius-sm` (4px) | Chips, small buttons |
| `--radius-md` (6px) | Rows, inputs |
| `--radius-lg` (8px) | Buttons, cards, menus |
| `--radius-xl` (10px) | Segmented controls, panels |
| `--radius-2xl` (14px) | Dialogs, large cards |
| `--radius-full` (999px) | Pills |

Circles (`50%`) and the app icon's shape are not on the scale.

### Scrollbars

| Token | Sets |
|---|---|
| `--scrollbar-size` | Width of every scrollbar, the editor's included |
| `--scrollbar-inset` | Space between the handle and the edge of its track |
| `--scrollbar-handle`, `--scrollbar-handle-hover`, `--scrollbar-handle-active` | The handle, at rest, hovered and dragged. They follow `--text` |

Spacing has no tokens: restyle it with the hooks below.

## Hooks

Class names are not an interface: Svelte rewrites them and refactors rename them. These
attributes stay:

| `data-hush` | Part |
|---|---|
| `unlock` | The Unlock screen |
| `top-bar` | The bar at the top of the workspace |
| `sidebar` | The left column |
| `tabs` | A segmented control: Tree / Recent / Suggestions, Source / Live, and the others |
| `folder-tree` | The folder tree |
| `folder-row` | A folder in the tree |
| `note-list` | A list of notes: search results, Recently opened, Suggestions |
| `note-row` | A note, in the tree or in a list |
| `search-filters` | The filter panel under the search field |
| `note` | The open note: header and editor |
| `note-header` | Its folder, title and toolbar |
| `editor` | The editor. `data-mode` is `source` or `live` |
| `find-bar` | Find and replace in the note |
| `link-bar` | The bar over a link in Live |
| `details` | The right column |
| `details-section` | A section in it: Details, Backlinks, Outgoing links, Related, Internals |
| `graph` | The graph view |
| `activity` | The Activity panel |
| `settings` | The Settings page |
| `settings-section` | A section of it. Each also has an `id` (`settings-general`, `settings-security`, …) |
| `import` | The Import page |
| `trash` | The Trash page |
| `dialog` | A dialog drawn by the app |
| `theme-keep` | The "Keep this theme?" question. It uses system colours, not the tokens, so that a theme cannot make it unreadable by accident |
| `theme-notice` | The notice that the stored theme could not be loaded |
| `context-menu` | A right-click menu |
| `fullscreen-hint` | "Press F11 to exit full screen", shown for a moment on entering full screen |
| `closing` | The screen shown while the vault locks or Hush closes |

In reading mode (Ctrl+Shift+F) the `note` part also has `data-reading`, so
`[data-hush="note"][data-reading]` styles the note only while it is on.

Inside a part, select by element and ARIA state where you can
(`[data-hush="note-row"][aria-selected="true"]`, `[data-hush="tabs"] button[aria-pressed="true"]`).

## Not reachable from CSS

- The native title bar and native dialogs (open/save, the confirmation questions): light or dark only.
- The graph's nodes, edges and labels are drawn on a canvas: tokens only (`--graph-*`,
  `--accent`, `--muted`, `--text`, `--sans`).
- Diagrams are SVG that mermaid generates from the tokens. Their inner structure carries
  generated ids; restyle through tokens.

## For code that copies token values

Code that cannot use `var()` (canvas, WebGL, a library with colour maths of its own) reads
tokens through `src/lib/color.ts` (`tokenColor("--accent")` gives `{ r, g, b, a }` for any CSS
colour) and listens with `onThemeChange` from `src/lib/theme.ts`. Whatever changes tokens
without changing the scheme calls `themeChanged()` afterwards: the graph and visible diagrams
recolour, and the window's background follows `--bg`.
