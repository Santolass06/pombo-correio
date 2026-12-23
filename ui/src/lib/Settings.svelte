<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    changeSetting,
    chooseFolder,
    clearUnfinished,
    isAndroid,
    readableSize,
    settings,
    storage,
    type Change,
    type SettingsView,
    type Storage,
  } from "./api";
  import { texts } from "./texts";

  const t = texts.settings;

  let view = $state<SettingsView | null>(null);
  let space = $state<Storage | null>(null);
  let error = $state("");

  onMount(() => {
    attempt(async () => {
      view = await settings();
      space = await storage();
    });
  });

  async function attempt(f: () => Promise<void>) {
    error = "";
    try {
      await f();
    } catch (e) {
      error = String(e);
      view = await settings();
    }
  }

  const change = (to: Change) =>
    attempt(async () => {
      view = await changeSetting(to);
    });

  const pickFolder = () =>
    attempt(async () => {
      const place = isAndroid() ? null : await open({ directory: true });
      if (isAndroid() || typeof place === "string") view = await chooseFolder(place);
    });

  const clear = () =>
    attempt(async () => {
      space = await clearUnfinished();
    });
</script>

{#if error}
  <div class="card elev-sm" role="alert">{error}</div>
{/if}

{#if view}
  <div class="card elev-sm">
    <label class="card-title" for="person">{t.name.title}</label>
    <p id="person-body" class="text-muted" style="margin:var(--space-1) 0">{t.name.body}</p>
    <input
      id="person" class="input" autocomplete="name" maxlength="40" value={view.person} aria-describedby="person-body"
      onchange={(e) => change({ kind: "person", name: e.currentTarget.value })} />
    <div class="card-meta" role="status" style="margin-top: var(--space-1)">{t.name.shown(view.shown_as)}</div>
  </div>

  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{t.simple.title}</span>
      <input
        type="checkbox" class="switch" checked={view.simple_mode} aria-describedby="simple-body"
        onchange={(e) => change({ kind: "simple_mode", on: e.currentTarget.checked })} />
    </label>
    <p id="simple-body" class="text-muted" style="margin:var(--space-1) 0">{t.simple.body}</p>
    {#if view.simple_mode}
      <div class="card-meta">{view.people.length ? t.simple.choose : t.simple.nobody}</div>
      {#each view.people.filter((p) => !p.blocked) as p (p.fingerprint)}
        <label class="row" style="margin-top: var(--space-2)">
          <span class="grow truncate">{p.name}{p.member ? ` · ${t.member}` : ""}</span>
          <input
            type="checkbox" class="switch" checked={p.without_asking} aria-label={t.simple.from(p.name)}
            onchange={(e) => change({ kind: "without_asking", fingerprint: p.fingerprint, on: e.currentTarget.checked })} />
        </label>
      {/each}
    {/if}
  </div>

  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{t.hidden.title}</span>
      <input
        type="checkbox" class="switch" checked={view.hidden} aria-describedby="hidden-body"
        onchange={(e) => change({ kind: "hidden", on: e.currentTarget.checked })} />
    </label>
    <p id="hidden-body" class="text-muted" style="margin:var(--space-1) 0">{t.hidden.body}</p>
  </div>

  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{t.mobile.title}</span>
      <input
        type="checkbox" class="switch" checked={view.mobile_data} aria-describedby="mobile-body"
        onchange={(e) => change({ kind: "mobile_data", on: e.currentTarget.checked })} />
    </label>
    <p id="mobile-body" class="text-muted" style="margin:var(--space-1) 0">{t.mobile.body}</p>
  </div>

  <div class="card elev-sm">
    <div class="card-title">{t.folder.title}</div>
    <p class="text-muted" style="margin:var(--space-1) 0">{view.folder ? t.folder.chosen(view.folder) : t.folder.usual}</p>
    <div class="row">
      <span class="grow"></span>
      {#if view.folder}
        <button class="btn btn-ghost" onclick={() => change({ kind: "usual_folder" })}>{t.folder.reset}</button>
      {/if}
      <button class="btn btn-secondary" onclick={pickFolder}>{t.folder.choose}</button>
    </div>
  </div>

  {#if space}
    <div class="card elev-sm">
      <div class="card-title">{t.storage.title}</div>
      <p class="text-muted" style="margin:var(--space-1) 0">{t.storage.total(readableSize(space.total))}</p>
      <p class="text-muted" style="margin:var(--space-1) 0">
        {space.unfinished ? t.storage.unfinished(readableSize(space.unfinished)) : t.storage.nothing}
      </p>
      {#if space.unfinished}
        <div class="row">
          <span class="grow"></span>
          <button class="btn btn-secondary" onclick={clear}>{t.storage.clear}</button>
        </div>
      {/if}
    </div>
  {/if}

  <div class="card elev-sm">
    <div class="card-title">{t.blocked.title}</div>
    <p class="text-muted" style="margin:var(--space-1) 0">{t.blocked.body}</p>
    {#if view.people.length === 0}
      <div class="card-meta">{t.blocked.nobody}</div>
    {/if}
    {#each view.people as p (p.fingerprint)}
      {@const label = p.blocked ? t.blocked.unblock : t.blocked.block}
      <div class="row" style="margin-top: var(--space-2)">
        <span class="grow truncate">{p.name}{p.member ? ` · ${t.member}` : ""}</span>
        <button
          class="btn btn-secondary" aria-label="{label} {p.name}"
          onclick={() => change({ kind: "blocked", fingerprint: p.fingerprint, on: !p.blocked })}>{label}</button>
      </div>
    {/each}
  </div>
{/if}
