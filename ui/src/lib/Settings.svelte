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
    type Theme,
  } from "./api";
  import Icon from "./Icon.svelte";
  import type { Reception } from "./reception";
  import { LANGUAGES, languageName, said, texts, type Language } from "./texts";

  let {
    onLook,
    onFamily,
    number,
    reception,
  }: { onLook: (view: SettingsView) => void; onFamily: () => void; number: string; reception: Reception } = $props();

  type Toggle = "large_text" | "hidden" | "mobile_data" | "notices" | "keep_receiving" | "look_for_updates" | "install_updates";
  const THEMES: Theme[] = ["system", "light", "dark"];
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

  const changeTheme = (theme: Theme) =>
    attempt(async () => {
      view = await changeSetting({ kind: "theme", theme });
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
  <div class="card" role="alert">{said(error)}</div>
{/if}

{#snippet toggle(kind: Toggle, text: { title: string; body: string }, on: boolean)}
  <div class="item">
    <label class="row">
      <span class="card-title grow">{text.title}</span>
      <input
        type="checkbox" class="switch" checked={on} aria-describedby="{kind}-body"
        onchange={(e) => change({ kind, on: e.currentTarget.checked })} />
    </label>
    <p id="{kind}-body" class="text-muted">{text.body}</p>
  </div>
{/snippet}

{#if view}
  <h2>{t.groups.you}</h2>
  <div class="group">
    <button class="item link" onclick={onFamily}>
      <span class="grow">
        <span class="card-title" style="display: block">{texts.myFamily.title}</span>
        <span class="card-meta text-muted">{texts.myFamily.body}</span>
      </span>
      <Icon name="next" size={20} />
    </button>
    <div class="item">
      <label class="card-title" for="person">{t.name.title}</label>
      <p id="person-body" class="text-muted">{t.name.body}</p>
      <input
        id="person" class="input" style="margin: var(--space-2) 0" autocomplete="name" maxlength="40" value={view.person} aria-describedby="person-body"
        onchange={(e) => change({ kind: "person", name: e.currentTarget.value })} />
      <p role="status" class="break">{t.name.shown(view.shown_as)}</p>
    </div>
    <div class="item">
      <div class="card-title">{t.number.title}</div>
      <p class="text-muted">{t.number.body}</p>
      <div class="safety-number" style="margin-top: var(--space-2)">{number}</div>
    </div>
  </div>

  <h2>{t.groups.receiving}</h2>
  <div class="group">
    <div class="item">
      <label class="row">
        <span class="card-title grow">{t.simple.title}</span>
        <input
          type="checkbox" class="switch" checked={view.simple_mode} aria-describedby="simple-body"
          onchange={(e) => change({ kind: "simple_mode", on: e.currentTarget.checked })} />
      </label>
      <p id="simple-body" class="text-muted">{t.simple.body}</p>
      {#if view.simple_mode}
        <p style="margin-top: var(--space-2)">{view.people.length ? t.simple.choose : t.simple.nobody}</p>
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
    {#if isAndroid()}
      {@render toggle("keep_receiving", t.keep, view.keep_receiving)}
    {/if}
    {@render toggle("notices", t.notices, view.notices)}
    <div class="item">
      <div class="card-title">{t.folder.title}</div>
      <p class="text-muted break">{view.folder ? t.folder.chosen(view.folder) : t.folder.usual}</p>
      <div class="row" style="margin-top: var(--space-2); justify-content: flex-start">
        <button class="btn btn-secondary" onclick={pickFolder}>{t.folder.choose}</button>
        {#if view.folder}
          <button class="btn btn-ghost" onclick={() => change({ kind: "usual_folder" })}>{t.folder.reset}</button>
        {/if}
      </div>
    </div>
    {@render toggle("hidden", t.hidden, view.hidden)}
    <div class="item">
      <div class="card-title">{t.blocked.title}</div>
      <p class="text-muted">{t.blocked.body}</p>
      {#if view.people.length === 0}
        <p>{t.blocked.nobody}</p>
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
    <div class="item">
      <div class="card-title">{t.reception.title}</div>
      <p class="text-muted">
        {#if reception.state === "listening"}
          {t.reception.listening(reception.port)}
          {reception.announced ? t.reception.announced : t.reception.notAnnounced}
        {:else if reception.state === "failed"}
          {t.reception.stopped(said(reception.error))}
        {:else}
          {t.reception.starting}
        {/if}
      </p>
    </div>
  </div>

  <h2>{t.groups.app}</h2>
  <div class="group">
    {@render toggle("large_text", t.large, view.large_text)}
    <div class="item">
      <label class="card-title" for="theme">{t.theme.title}</label>
      <select id="theme" class="input" style="margin-top: var(--space-2)" value={view.theme} onchange={(e) => changeTheme(e.currentTarget.value as Theme)}>
        {#each THEMES as name (name)}<option value={name}>{t.theme[name]}</option>{/each}
      </select>
    </div>
    <div class="item">
      <label class="card-title" for="language">{t.language.title}</label>
      <select id="language" class="input" style="margin-top: var(--space-2)" value={view.language} onchange={(e) => changeLanguage(e.currentTarget.value as Language)}>
        {#each LANGUAGES as l (l)}<option value={l}>{languageName(l)}</option>{/each}
      </select>
    </div>
    {@render toggle("mobile_data", t.mobile, view.mobile_data)}
    {#if updatable}
      {@render toggle("look_for_updates", t.look, view.look_for_updates)}
      {#if view.look_for_updates}
        {@render toggle("install_updates", t.install, view.install_updates)}
      {/if}
    {/if}
    {#if space}
      <div class="item">
        <div class="card-title">{t.storage.title}</div>
        <p class="text-muted">{t.storage.total(readableSize(space.total))}</p>
        <p class="text-muted">
          {space.unfinished ? t.storage.unfinished(readableSize(space.unfinished)) : t.storage.nothing}
        </p>
        {#if space.unfinished}
          <button class="btn btn-secondary" style="margin-top: var(--space-2)" onclick={clear}>{t.storage.clear}</button>
        {/if}
      </div>
    {/if}
  </div>
{/if}
