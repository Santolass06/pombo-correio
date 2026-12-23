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
    updates,
    type Change,
    type SettingsView,
    type Storage,
  } from "./api";
  import { LANGUAGES, languageName, said, texts, type Language } from "./texts";

  let { onLook }: { onLook: (view: SettingsView) => void } = $props();

  type Toggle = "large_text" | "hidden" | "mobile_data" | "notices" | "keep_receiving" | "look_for_updates" | "install_updates";
  const t = texts.settings;

  let view = $state<SettingsView | null>(null);
  let space = $state<Storage | null>(null);
  let error = $state("");
  let updatable = $state(false);

  onMount(() => {
    attempt(async () => {
      view = await settings();
      space = await storage();
      updatable = (await updates()).possible;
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
      if (to.kind === "large_text") onLook(view);
    });

  const changeLanguage = (language: Language) =>
    attempt(async () => {
      view = await changeSetting({ kind: "language", language });
      onLook(view);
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
  <div class="card elev-sm" role="alert">{said(error)}</div>
{/if}

{#snippet toggle(kind: Toggle, text: { title: string; body: string }, on: boolean)}
  <div class="card elev-sm">
    <label class="row">
      <span class="card-title grow">{text.title}</span>
      <input
        type="checkbox" class="switch" checked={on} aria-describedby="{kind}-body"
        onchange={(e) => change({ kind, on: e.currentTarget.checked })} />
    </label>
    <p id="{kind}-body" class="text-muted" style="margin:var(--space-1) 0">{text.body}</p>
  </div>
{/snippet}

{#if view}
  <div class="card elev-sm">
    <label class="card-title" for="language">{t.language.title}</label>
    <select id="language" class="input" value={view.language} onchange={(e) => changeLanguage(e.currentTarget.value as Language)}>
      {#each LANGUAGES as l (l)}<option value={l}>{languageName(l)}</option>{/each}
    </select>
  </div>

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

  {@render toggle("large_text", t.large, view.large_text)}
  {@render toggle("hidden", t.hidden, view.hidden)}
  {@render toggle("notices", t.notices, view.notices)}
  {#if isAndroid()}
    {@render toggle("keep_receiving", t.keep, view.keep_receiving)}
  {/if}
  {@render toggle("mobile_data", t.mobile, view.mobile_data)}
  {#if updatable}
    {@render toggle("look_for_updates", t.look, view.look_for_updates)}
    {#if view.look_for_updates}
      {@render toggle("install_updates", t.install, view.install_updates)}
    {/if}
  {/if}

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
