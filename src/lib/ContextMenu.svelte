<script lang="ts">
  import { tick } from "svelte";
  import Icon, { type IconName } from "$lib/Icon.svelte";

  export type MenuItem = {
    label: string;
    icon: IconName;
    action: () => void;
    danger?: boolean;
    /** A line above it. */
    separated?: boolean;
  };

  type Props = {
    /** Viewport coordinates the menu opens at; it is kept on screen. */
    x: number;
    y: number;
    label: string;
    items: MenuItem[];
    /** A line of text above the items, e.g. while some of them are still being looked up. */
    note?: string;
    /** How many more items can still come: the menu keeps room for them, so nothing moves under the pointer. */
    pending?: number;
    /** `refocus` is true when closed with Escape, so focus can go back where it was. */
    onclose: (refocus: boolean) => void;
  };
  let { x, y, label, items, note = "", pending = 0, onclose }: Props = $props();

  let menu = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);
  // Hidden until measured, so it never flashes at the corner.
  let placed = $state(false);

  // Place at the pointer, flipped back inside the window when it would overflow.
  $effect(() => {
    const el = menu;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    left = Math.max(4, Math.min(x, window.innerWidth - width - 4));
    top = Math.max(4, Math.min(y, window.innerHeight - height - 4));
    placed = true;
  });

  // The first item, or the menu itself while items can still come above it.
  $effect(() => {
    const el = menu;
    if (!el) return;
    const waiting = pending > 0;
    void tick().then(() => {
      if (el.contains(document.activeElement) && document.activeElement !== el) return;
      if (waiting) el.focus();
      else buttons()[0]?.focus();
    });
  });

  function buttons(): HTMLButtonElement[] {
    return [...(menu?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
  }

  function onkeydown(e: KeyboardEvent) {
    const list = buttons();
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    let handled = true;
    switch (e.key) {
      case "ArrowDown":
        list[(i + 1) % list.length]?.focus();
        break;
      case "ArrowUp":
        list[(Math.max(i, 0) - 1 + list.length) % list.length]?.focus();
        break;
      case "Home":
        list[0]?.focus();
        break;
      case "End":
        list[list.length - 1]?.focus();
        break;
      case "Escape":
        onclose(true);
        break;
      case "Tab":
        onclose(false);
        break;
      default:
        handled = false;
    }
    if (handled) {
      e.preventDefault();
      e.stopPropagation();
    }
  }

  function run(item: MenuItem) {
    onclose(false);
    item.action();
  }

  function outside(e: Event) {
    if (!menu?.contains(e.target as Node)) onclose(false);
  }
</script>

<svelte:window onpointerdowncapture={outside} onblur={() => onclose(false)} onresize={() => onclose(false)} />
<svelte:document onscrollcapture={() => onclose(false)} />

<div
  class="context-menu"
  data-hush="context-menu"
  role="menu"
  tabindex="-1"
  aria-label={label}
  bind:this={menu}
  style:left="{left}px"
  style:top="{top}px"
  style:visibility={placed ? "visible" : "hidden"}
  {onkeydown}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#if note}<div class="note" role="status" style:--rows={Math.max(pending, 1)}>{note}</div>{/if}
  {#each items as item (item.label)}
    {#if item.separated}<hr />{/if}
    <button role="menuitem" class="ghost" class:danger={item.danger} tabindex="-1" onclick={() => run(item)}>
      <Icon name={item.icon} size={14} />
      {item.label}
    </button>
  {/each}
</div>

<style>
  .context-menu {
    --row: 32px;
    position: fixed;
    z-index: 50;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--raised);
    box-shadow: var(--shadow);
  }

  button {
    justify-content: flex-start;
    color: var(--text);
    font-size: var(--fs-md);
  }

  .note {
    height: calc(var(--rows) * var(--row));
    padding: 6px 10px;
    color: var(--muted);
    font-size: var(--fs-md);
  }

  hr {
    width: 100%;
    margin: 4px 0;
    border: 0;
    border-top: 1px solid var(--border);
  }

  .context-menu:focus {
    outline: none;
  }

  button.danger {
    color: var(--danger);
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
