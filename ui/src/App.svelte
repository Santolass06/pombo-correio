<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    onEvent,
    cancel,
    acceptDevice,
    answerAsk,
    giveUpSend,
    rejectDevice,
    resumeSend,
    devices,
    isAndroid,
    openReceived,
    sendAndroid,
    sendFile,
    sendShared,
    receptionState,
    identity,
    startFailure,
    pendingShare,
    pending,
    screenReady,
    readableSize,
    familyView,
    settings,
    showNotice,
    updates,
    installUpdate,
    updateLater,
    type Newer,
    type Answer,
    type FamilyView,
    type Me,
    type Event,
    type SettingsView,
    type SharedItem,
    type Neighbor,
  } from "./lib/api";
  import Family from "./lib/Family.svelte";
  import Settings from "./lib/Settings.svelte";
  import Setup from "./lib/Setup.svelte";
  import { news } from "./lib/family";
  import { noticeText } from "./lib/notice";
  import { every } from "./lib/timing";
  import { merge, type Reception } from "./lib/reception";
  import { said, speak, texts, type Language } from "./lib/texts";
  import { apply, open as stillOpen, type Transfer } from "./lib/transfers";

  type Tab = "family" | "network" | "transfers" | "settings";
  const TABS: Tab[] = ["family", "network", "transfers", "settings"];

  let me = $state<Me | null>(null);
  let failedToStart = $state<string | null>(null);
  let neighbors = $state<Neighbor[]>([]);
  let searching = $state(false);
  let reception = $state<Reception>({ state: "starting" });
  let transfers = $state<Transfer[]>([]);
  let tab = $state<Tab>("network");
  let familyProblem = $state<string | null>(null);
  let familyNews = $state<string[]>([]);
  let familyPanel = $state<ReturnType<typeof Family> | undefined>();
  let theme = $state<"auto" | "light" | "dark">("auto");
  let notice = $state("");
  let alert = $state("");
  let toConfirm = $state<Extract<Event, { kind: "to_confirm" }>[]>([]);
  let waiting = $state<Extract<Event, { kind: "awaiting_acceptance" }>[]>([]);
  let requests = $state<Extract<Event, { kind: "request" }>[]>([]);
  let onMobileData = $state<Extract<Event, { kind: "on_mobile_data" }>[]>([]);
  let asked = $state<Extract<Event, { kind: "asked" }>[]>([]);
  let share = $state<SharedItem[]>([]);
  let newer = $state<Newer | null>(null);

  let language = $state("");
  let setup = $state<SettingsView | null | undefined>();
  look({ language: "system", large_text: false });

  const relatives = $derived(neighbors.filter((n) => n.member));
  const strangers = $derived(neighbors.filter((n) => !n.member));
  const inProgress = $derived(transfers.filter(stillOpen));

  onMount(() => {
    let alive = true;
    const stop = { fn: () => {} };

    (async () => {
      failedToStart = await startFailure();
      if (failedToStart) return;
      const chosen = await settings();
      look(chosen);
      setup = chosen.set_up ? null : chosen;
      const off = await onEvent(handle);
      if (!alive) return off();
      stop.fn = off;
      const now = await receptionState();
      reception = merge(reception, now);
      for (const p of await pending()) handle(p, false);
      await screenReady();
      newer = (await updates()).newer;
      me = await identity();
      if (me.notices.length) alert = me.notices.map(said).join(" ");
      const family = await familyView();
      heed(family);
      if (family.panel && tab === "network") tab = "family";
      search();
      checkShare();
    })().catch((error) => {
      notice = String(error);
      setup ??= null;
    });

    document.addEventListener("visibilitychange", onReturn);

    const stopSearching = every(4000, () => {
      if ((tab === "network" || tab === "family") && !searching && document.visibilityState === "visible") search(true);
    });

    return () => {
      alive = false;
      stopSearching();
      document.removeEventListener("visibilitychange", onReturn);
      stop.fn();
    };
  });

  function heed(family: FamilyView) {
    familyProblem = family.problem;
    familyNews = news(family, texts.family);
  }

  async function familyChanged() {
    if (familyPanel) await familyPanel.refresh();
    else heed(await familyView());
  }

  function onReturn() {
    if (document.visibilityState !== "visible") return;
    checkShare();
    void familyChanged();
  }

  async function checkShare() {
    try {
      const fresh = await pendingShare();
      if (fresh.length === 0) return;
      share = fresh;
      if (tab !== "family") tab = relatives.length ? "family" : "network";
      search(true);
    } catch (error) {
      notice = String(error);
    }
  }

  function handle(e: Event, live = true) {
    if (e.kind === "reception") {
      reception = merge(reception, e);
      return;
    }

    if (e.kind === "invitation") {
      tab = "family";
      familyPanel?.refresh();
      return;
    }

    if (e.kind === "family") {
      void familyChanged();
      return;
    }

    if (e.kind === "update") {
      void updates().then((u) => (newer = u.newer));
      return;
    }

    if (e.kind === "notice") {
      const [title, body] = noticeText(e, texts.notice);
      void showNotice(title, body).catch((error) => console.warn(error));
      return;
    }

    if (e.kind === "alert") {
      alert = e.text;
      return;
    }

    if (e.kind === "to_confirm" || e.kind === "awaiting_acceptance") {
      toConfirm = toConfirm.filter((p) => p.key !== e.key);
      waiting = waiting.filter((p) => p.key !== e.key);
      if (e.kind === "to_confirm") toConfirm = [...toConfirm, e];
      else waiting = [...waiting, e];
      return;
    }

    if (e.kind === "request") {
      requests = [...requests.filter((p) => p.fingerprint !== e.fingerprint), e];
      return;
    }

    if (e.kind === "on_mobile_data") {
      onMobileData = [...onMobileData.filter((x) => x.key !== e.key), e];
      return;
    }

    if (e.kind === "asked" || e.kind === "ask_ended") {
      const others = asked.filter((a) => a.id !== e.id);
      asked = e.kind === "asked" ? [...others, e] : others;
      return;
    }

    if (e.kind === "through_relay") {
      notice = texts.transfer.throughRelay;
      return;
    }

    if (e.kind === "destination") {
      notice = texts.send.talkingTo(e.name);
      return;
    }

    const changed = apply(transfers, e);
    transfers = changed.transfers;
    if (live && (e.kind === "offer" || e.kind === "waiting")) tab = "transfers";
    if (changed.notice) notice = changed.notice;
  }

  async function search(quiet = false) {
    if (!quiet) searching = true;
    try {
      neighbors = await devices();
    } catch (error) {
      if (!quiet) notice = String(error);
    } finally {
      searching = false;
    }
  }

  async function sendTo(destination: Neighbor) {
    try {
      if (share.length > 0) {
        await sendShared(destination, share);
        share = [];
        return;
      }
      if (isAndroid()) {
        await sendAndroid(destination);
        return;
      }
      const chosen = await open({ multiple: false, title: texts.send.pick });
      if (typeof chosen !== "string") return;
      await sendFile(chosen, destination);
    } catch (error) {
      notice = String(error);
    }
  }

  async function decide(key: string, equal: boolean) {
    const p = toConfirm.find((x) => x.key === key);
    toConfirm = toConfirm.filter((x) => x.key !== key);
    if (!p) return;
    try {
      if (equal) await resumeSend(key, p.safety_number);
      else await giveUpSend(key);
    } catch (error) {
      notice = String(error);
    }
  }

  async function tryAgain(key: string, yes: boolean) {
    waiting = waiting.filter((x) => x.key !== key);
    onMobileData = onMobileData.filter((x) => x.key !== key);
    try {
      if (yes) await resumeSend(key, null);
      else await giveUpSend(key);
    } catch (error) {
      notice = String(error);
    }
  }

  async function answer(fingerprint: string, accepts: boolean) {
    try {
      if (accepts) {
        await acceptDevice(fingerprint);
        notice = texts.request.accepted;
      } else await rejectDevice(fingerprint);
      requests = requests.filter((x) => x.fingerprint !== fingerprint);
    } catch (error) {
      notice = String(error);
    }
  }

  async function answerFile(id: string, said: Answer) {
    asked = asked.filter((a) => a.id !== id);
    try {
      await answerAsk(id, said);
    } catch (error) {
      notice = String(error);
    }
  }

  async function update(now: boolean) {
    try {
      if (now) await installUpdate();
      else {
        await updateLater();
        newer = null;
      }
    } catch (error) {
      alert = String(error);
    }
  }

  async function openFile(key: string) {
    try {
      await openReceived(key);
    } catch (error) {
      notice = String(error);
    }
  }

  function look(chosen: { language: Language; large_text: boolean }) {
    language = speak(chosen.language, navigator.language);
    document.documentElement.lang = language;
    document.documentElement.classList.toggle("large", chosen.large_text);
  }

  function setUp(customise: boolean) {
    setup = null;
    if (customise) tab = "settings";
  }

  function throughput(t: Transfer): string {
    return t.speed > 0 ? `${readableSize(t.speed)}/s` : "";
  }

  function percentage(t: Transfer): number {
    return Math.round((t.done / Math.max(t.total, 1)) * 100);
  }

  function switchTheme() {
    theme = theme === "auto" ? "dark" : theme === "dark" ? "light" : "auto";
    const root = document.documentElement;
    if (theme === "auto") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", theme);
  }
</script>

{#key language}
{#if failedToStart}
<div class="app">
  <div class="card elev-sm" role="alert">
    <strong>{texts.identityUnreadable.title}</strong>
    <p>{said(failedToStart)}</p>
    <p>{texts.identityUnreadable.body}</p>
  </div>
</div>
{:else}
<div class="app">
  <header class="nav row">
    <h1 class="nav-brand">Pombo-Correio</h1>
    <button class="btn btn-ghost" onclick={switchTheme}>
      {theme === "auto" ? texts.theme.automatic : theme === "dark" ? texts.theme.dark : texts.theme.light}
    </button>
  </header>

  {#if setup === null}
  <nav class="tabs seg" aria-label="Pombo-Correio">
    {#each TABS as name (name)}
      <button class="seg-opt btn" aria-current={tab === name ? "page" : undefined} onclick={() => (tab = name)}>
        {texts.tabs[name]}{name === "transfers" && inProgress.length ? ` (${inProgress.length})` : ""}
      </button>
    {/each}
  </nav>
  {/if}

  <main>
  {#if reception.state === "failed"}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.notReceiving}</strong>
      <div class="card-meta text-muted">{said(reception.error)}</div>
    </div>
  {/if}

  {#if familyNews.length > 0 && tab !== "family"}
    <div class="card elev-sm row" role="status" style="margin-bottom: var(--space-4)">
      <span class="grow">{#each familyNews as line (line)}<span style="display: block">{line}</span>{/each}</span>
      <button class="btn btn-ghost" aria-label="{texts.look}: {texts.tabs.family}" onclick={() => (tab = "family")}>{texts.look}</button>
    </div>
  {/if}

  {#if familyProblem && tab !== "family"}
    <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
      <span class="grow"><strong>{texts.family.problem}:</strong> {said(familyProblem)}</span>
      <button class="btn btn-ghost" onclick={() => (tab = "family")}>{texts.tabs.family}</button>
    </div>
  {/if}

  {#if alert}
    <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
      <span class="grow">{said(alert)}</span>
      <button class="btn btn-ghost" onclick={() => (alert = "")}>{texts.close}</button>
    </div>
  {/if}

  {#if newer}
    <div class="card elev-sm" role="status" style="margin-bottom: var(--space-4)">
      <strong>{texts.update.title(newer.version)}</strong>
      {#if newer.notes}<p class="text-muted" style="margin:var(--space-1) 0; white-space: pre-line">{newer.notes}</p>{/if}
      {#if !newer.installs}
        <p style="margin:var(--space-1) 0">{texts.update.bySystem}</p>
      {:else if newer.stage !== "offered"}
        <p style="margin:var(--space-1) 0">{texts.update[newer.stage]}</p>
      {/if}
      {#if newer.stage === "offered"}
        <div class="row" style="margin-top: var(--space-3)">
          <span class="grow"></span>
          <button class="btn btn-ghost" onclick={() => update(false)}>{texts.update.later}</button>
          {#if newer.installs}
            <button class="btn btn-primary" onclick={() => update(true)}>{texts.update.install}</button>
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  {#each toConfirm as p (p.key)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      {#if p.changed}
        <strong>{texts.confirm.changedTitle(p.name)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{texts.confirm.changedBody}</p>
      {:else}
        <strong>{texts.confirm.title(p.name)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{texts.confirm.body}</p>
      {/if}
      <div class="safety-number">{p.safety_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => decide(p.key, false)}>{texts.confirm.no}</button>
        <button class="btn btn-primary" onclick={() => decide(p.key, true)}>{texts.confirm.yes}</button>
      </div>
    </div>
  {/each}

  {#each requests as p (p.fingerprint)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.request.title(p.name, p.file, readableSize(p.size))}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.request.body}</p>
      <div class="safety-number">{p.safety_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => answer(p.fingerprint, false)}>{texts.request.no}</button>
        <button class="btn btn-primary" onclick={() => answer(p.fingerprint, true)}>{texts.request.yes}</button>
      </div>
    </div>
  {/each}

  {#each onMobileData as p (p.key)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.mobileData.title(p.file, readableSize(p.size))}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.mobileData.body(p.name)}</p>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => tryAgain(p.key, false)}>{texts.mobileData.no}</button>
        <button class="btn btn-primary" onclick={() => tryAgain(p.key, true)}>{texts.mobileData.yes}</button>
      </div>
    </div>
  {/each}

  {#each asked as a (a.id)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.asked.title(a.name, a.file, readableSize(a.size))}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.asked.body}</p>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => answerFile(a.id, "no")}>{texts.asked.no}</button>
        <button class="btn btn-secondary" onclick={() => answerFile(a.id, "yes_for_a_while")}>{texts.asked.yesForAWhile}</button>
        <button class="btn btn-primary" onclick={() => answerFile(a.id, "yes")}>{texts.asked.yes}</button>
      </div>
    </div>
  {/each}

  {#each waiting as p (p.key)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{texts.waiting.title(p.name)}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{texts.waiting.body}</p>
      <div class="safety-number">{p.my_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={() => tryAgain(p.key, false)}>{texts.waiting.no}</button>
        <button class="btn btn-primary" onclick={() => tryAgain(p.key, true)}>{texts.waiting.yes}</button>
      </div>
    </div>
  {/each}

  {#if notice}
    <div class="card elev-sm row" style="margin-bottom: var(--space-4)">
      <span class="grow">{said(notice)}</span>
      <button class="btn btn-ghost" onclick={() => (notice = "")}>{texts.close}</button>
    </div>
  {/if}

  {#if share.length > 0 && (tab === "network" || tab === "family")}
    <div class="card elev-sm row" style="margin-bottom: var(--space-4)">
      <div class="grow">
        <div class="card-title truncate">
          {share.length === 1 ? share[0].name : texts.send.files(share.length)}
        </div>
        <div class="card-meta text-muted">{texts.send.where}</div>
      </div>
      <button class="btn btn-ghost" onclick={() => (share = [])}>{texts.cancel}</button>
    </div>
  {/if}

  {#snippet devicesOf(list: Neighbor[])}
    <div class="list">
      {#each list as v (v.member ?? v.address)}
        <div class="card elev-sm row">
          <div class="grow">
            <div class="card-title truncate">{v.name}</div>
            <div class="card-meta text-muted truncate">{v.away ? texts.away : v.address}</div>
          </div>
          <button class="btn btn-primary btn-block-mobile" aria-label="{share.length > 0 ? texts.send.here : texts.send.file} · {v.name}" onclick={() => sendTo(v)}>
            {share.length > 0 ? texts.send.here : texts.send.file}
          </button>
        </div>
      {/each}
    </div>
  {/snippet}

  {#if setup}
    <Setup view={setup} onDone={setUp} />
  {:else if setup === undefined}
    <p class="text-muted" role="status">{texts.settings.reception.starting}</p>
  {:else if tab === "network"}
    <div class="row" style="margin-bottom: var(--space-4)">
      <h2 class="grow" style="margin:0">{texts.nearby.title}</h2>
      <button class="btn btn-secondary" onclick={() => search()} disabled={searching}>
        {searching ? texts.nearby.searching : texts.nearby.search}
      </button>
    </div>

    {#if strangers.length === 0}
      <div class="card elev-sm empty">
        <h2>{texts.nearby.none}</h2>
        <p class="text-muted">{texts.nearby.noneBody}</p>
      </div>
    {:else}
      {@render devicesOf(strangers)}
    {/if}

  {:else if tab === "transfers"}
    {#if transfers.length === 0}
      <div class="card elev-sm empty">
        <h2>{texts.transfer.none}</h2>
        <p class="text-muted">{texts.transfer.noneBody}</p>
      </div>
    {:else}
      <div class="list">
        {#each transfers as t (t.key)}
          <div class="card elev-sm">
            <div class="row">
              <div class="grow">
                <div class="card-title truncate">{t.file}</div>
                {#if t.size > 0}<div class="card-meta text-muted">{readableSize(t.size)}</div>{/if}
              </div>
              <span class="tag {t.status === 'running' || t.status === 'done' ? 'tag-accent' : 'tag-outline'}">
                {texts.transfer.status[t.status]}
              </span>
            </div>

            {#if t.status === "running"}
              <div class="bar" role="progressbar" aria-label={t.file} aria-valuenow={percentage(t)} style="margin-top: var(--space-3)">
                <div style="width: {percentage(t)}%"></div>
              </div>
              <div class="row" style="margin-top: var(--space-2)">
                <div class="card-meta text-muted grow">
                  {percentage(t)}% · {texts.transfer.chunks(t.done, t.total)}{throughput(t) ? ` · ${throughput(t)}` : ""}
                </div>
                <button class="btn btn-ghost" aria-label="{texts.cancel} {t.file}" onclick={() => cancel(t.key)}>{texts.cancel}</button>
              </div>
            {/if}

            {#if t.status === "waiting"}
              <div class="row" style="margin-top: var(--space-2)">
                <span class="grow"></span>
                <button class="btn btn-ghost" aria-label="{texts.cancel} {t.file}" onclick={() => cancel(t.key)}>{texts.cancel}</button>
              </div>
            {/if}

            {#if t.detail}
              <div class="card-meta text-muted {t.status === 'done' ? 'truncate' : ''}" style="margin-top: var(--space-2)">
                {said(t.detail)}
              </div>
            {/if}
            {#if t.canOpen}
              <div class="row" style="margin-top: var(--space-2)">
                <button class="btn btn-primary" aria-label="{texts.openReceived} {t.file}" onclick={() => openFile(t.key)}>
                  {texts.openReceived}
                </button>
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

  {:else if tab === "family"}
    {#if relatives.length > 0}
      <h2 style="margin-top:0">{texts.nearby.family}</h2>
      {@render devicesOf(relatives)}
      <h2>{texts.tabs.family}</h2>
    {/if}
    <Family bind:this={familyPanel} onChange={heed} {neighbors} />

  {:else}
    <h2 style="margin-top:0">{texts.tabs.settings}</h2>
    <div class="list">
      <div class="card elev-sm">
        <div class="card-title">{texts.settings.number.title}</div>
        <p class="text-muted" style="margin:var(--space-1) 0">
          {texts.settings.number.body}
        </p>
        <div class="safety-number">{me?.safety_number ?? ""}</div>
      </div>

      <div class="card elev-sm">
        <div class="card-title">{texts.settings.reception.title}</div>
        <div class="card-meta text-muted">
          {#if reception.state === "listening"}
            {texts.settings.reception.listening(reception.port)}
            {reception.announced
              ? texts.settings.reception.announced
              : texts.settings.reception.notAnnounced}
          {:else if reception.state === "failed"}
            {texts.settings.reception.stopped(said(reception.error))}
          {:else}
            {texts.settings.reception.starting}
          {/if}
        </div>
      </div>

      <Settings onLook={look} />
    </div>
  {/if}
  </main>
</div>
{/if}
{/key}
