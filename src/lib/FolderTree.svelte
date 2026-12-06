<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import { folderNodes, type FolderNode } from "$lib/folderTree";
  import Icon from "$lib/Icon.svelte";
  import { normalizeFolder } from "$lib/markdown";
  import { formatSize } from "$lib/size";

  type Props = {
    folders: string[];
    /** Bytes per folder and below it, by lowercased path; "" is the vault. */
    sizes: ReadonlyMap<string, number>;
    /** `null` is "All notes". */
    selected: string | null;
    onselect: (folder: string | null) => void;
    oncreate: (folder: string) => void;
  };
  let { folders, sizes, selected, onselect, oncreate }: Props = $props();

  type Node = FolderNode;

  const tree = $derived(folderNodes(folders));

  const expanded = new SvelteSet<string>();
  let naming = $state(false);
  let newName = $state("");

  function select(path: string | null) {
    onselect(path);
    // Keep the selected folder's ancestors open.
    const parts = (path ?? "").split("/");
    for (let i = 1; i < parts.length; i++) expanded.add(parts.slice(0, i).join("/"));
  }

  function toggle(path: string) {
    if (expanded.has(path)) expanded.delete(path);
    else expanded.add(path);
  }

  function create(e: SubmitEvent) {
    e.preventDefault();
    const name = normalizeFolder(newName);
    naming = false;
    newName = "";
    if (!name) return;
    const path = selected ? `${selected}/${name}` : name;
    if (selected) expanded.add(selected);
    oncreate(path);
    select(path);
  }

  function focusOnMount(el: HTMLInputElement) {
    el.focus();
  }
</script>

<nav aria-label="Folders" data-hush="folder-tree">
  <div class="heading">
    <span>Folders</span>
    <button
      class="ghost small icon"
      onclick={() => (naming = true)}
      aria-label="New folder"
      title="New folder inside the selected folder"
    >
      <Icon name="folderPlus" />
    </button>
  </div>

  {#if naming}
    <form onsubmit={create}>
      <input
        placeholder={selected ? `New folder in ${selected}` : "New folder"}
        aria-label="New folder name"
        bind:value={newName}
        onblur={() => (naming = false)}
        onkeydown={(e) => e.key === "Escape" && (naming = false)}
        {@attach focusOnMount}
      />
    </form>
  {/if}

  <ul>
    <li>
      <div class="row" data-hush="folder-row" class:selected={selected === null}>
        <span class="twisty"></span>
        <button class="name" onclick={() => select(null)}>All notes</button>
        <span class="size">{formatSize(sizes.get("") ?? 0)}</span>
      </div>
    </li>
    {@render branch(tree, 0)}
  </ul>
</nav>

{#snippet branch(nodes: Node[], depth: number)}
  {#each nodes as node (node.path)}
    <li>
      <div class="row" data-hush="folder-row" class:selected={selected?.toLowerCase() === node.path.toLowerCase()} style:padding-left="{depth * 16}px">
        {#if node.children.length > 0}
          <button
            class="twisty"
            aria-label="{expanded.has(node.path) ? 'Collapse' : 'Expand'} {node.name}"
            aria-expanded={expanded.has(node.path)}
            onclick={() => toggle(node.path)}
          >
            <Icon name={expanded.has(node.path) ? "chevronDown" : "chevronRight"} size={14} strokeWidth={2} />
          </button>
        {:else}
          <span class="twisty"></span>
        {/if}
        <button class="name" title={node.path} onclick={() => select(node.path)}>
          <Icon name="folder" />
          <span>{node.name}</span>
        </button>
        {#if sizes.has(node.path.toLowerCase())}
          <span class="size">{formatSize(sizes.get(node.path.toLowerCase()) ?? 0)}</span>
        {/if}
      </div>
      {#if node.children.length > 0 && expanded.has(node.path)}
        <ul>{@render branch(node.children, depth + 1)}</ul>
      {/if}
    </li>
  {/each}
{/snippet}

<style>
  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-left: 8px;
    font-size: var(--fs-xs);
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .row {
    display: flex;
    align-items: center;
    height: 30px;
    border-radius: var(--radius-md);
    font-size: var(--fs-row);
  }

  .row:hover {
    background: var(--hover);
  }

  .row.selected {
    background: var(--selection);
    color: var(--selection-text);
    font-weight: 500;
  }

  .row button {
    min-height: 28px;
    border: none;
    background: none;
    color: inherit;
    font-weight: inherit;
  }

  .twisty {
    width: 24px;
    flex: none;
    padding: 0;
    color: var(--muted);
  }

  .row button.twisty {
    padding: 0;
    color: var(--muted);
  }

  .name {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    gap: 6px;
    padding: 0 8px 0 0;
    text-align: left;
  }

  /* Muted, right-aligned at the row's end; the name truncates before it does. */
  .size {
    flex: none;
    padding-right: 8px;
    font-size: var(--fs-sm);
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .row.selected .size {
    color: inherit;
    opacity: 0.75;
  }

  .name :global(svg) {
    color: var(--muted);
  }

  .name span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
