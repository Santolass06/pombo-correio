<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    onEvent,
    cancel,
    acceptDevice,
    forgetDevice,
    olderNumbers,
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
    type Theme,
    type SharedItem,
    type Neighbor,
  } from "./lib/api";
  import Icon from "./lib/Icon.svelte";
  import Pigeon from "./lib/Pigeon.svelte";
  import { kindOf } from "./lib/device";
  import Family from "./lib/Family.svelte";
  import Guests from "./lib/Guests.svelte";
  import Settings from "./lib/Settings.svelte";
  import Setup from "./lib/Setup.svelte";
  import { news } from "./lib/family";
  import { noticeText } from "./lib/notice";
  import { every } from "./lib/timing";
  import { merge, type Reception } from "./lib/reception";
  import { said, speak, texts, type Language } from "./lib/texts";
  import { apply, open as stillOpen, percentage, secondsLeft, type Transfer } from "./lib/transfers";

  type Tab = "send" | "files" | "settings" | "family";
  const TABS = ["send", "files", "settings"] as const;

  let me = $state<Me | null>(null);
  let failedToStart = $state<string | null>(null);
  let neighbors = $state<Neighbor[]>([]);
  let searching = $state(false);
  let reception = $state<Reception>({ state: "starting" });
  let transfers = $state<Transfer[]>([]);
  let tab = $state<Tab>("send");
  let familyProblem = $state<string | null>(null);
  let familyNews = $state<string[]>([]);
  let familyPanel = $state<ReturnType<typeof Family> | undefined>();
  let inFamily = $state(false);
  let hasRelay = $state(false);
  let notice = $state("");
  let alert = $state("");
  let older = $state<Record<string, string[]>>({});
  let toConfirm = $state<Extract<Event, { kind: "to_confirm" }>[]>([]);
  let waiting = $state<Extract<Event, { kind: "awaiting_acceptance" }>[]>([]);
  let requests = $state<Extract<Event, { kind: "request" }>[]>([]);
  let onMobileData = $state<Extract<Event, { kind: "on_mobile_data" }>[]>([]);
  let asked = $state<Extract<Event, { kind: "asked" }>[]>([]);
  let share = $state<SharedItem[]>([]);
  let newer = $state<Newer | null>(null);

  let language = $state("");
  let setup = $state<SettingsView | null | undefined>();
  look({ language: "system", theme: "system", large_text: false });

  const relatives = $derived(neighbors.filter((n) => n.member));
  const strangers = $derived(neighbors.filter((n) => !n.member));
  const onTheMove = $derived(transfers.filter(stillOpen).length + asked.length + requests.length);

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
      search();
      checkShare();
    })().catch((error) => {
      notice = String(error);
      setup ??= null;
    });

    document.addEventListener("visibilitychange", onReturn);

    const stopSearching = every(4000, () => {
      if ((tab === "send" || tab === "family") && !searching && document.visibilityState === "visible") search(true);
    });

    return () => {
      alive = false;
      stopSearching();
      document.removeEventListener("visibilitychange", onReturn);
      stop.fn();
    };
  });

  function heed(family: FamilyView) {
    inFamily = !!family.panel;
    hasRelay = !!family.panel?.relay;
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
      tab = "send";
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
      if (e.kind === "to_confirm") {
        toConfirm = [...toConfirm, e];
        void lookForOlder(e.name, e.safety_number);
      } else waiting = [...waiting, e];
      return;
    }

    if (e.kind === "request") {
      requests = [...requests.filter((p) => p.fingerprint !== e.fingerprint), e];
      void lookForOlder(e.name, e.safety_number);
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
    if (live && (e.kind === "offer" || e.kind === "waiting")) tab = "files";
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

  async function lookForOlder(name: string, number: string) {
    try {
      older[number] = await olderNumbers(name, number);
    } catch (error) {
      older[number] = [];
      notice = String(error);
    }
  }

  async function decide(key: string, equal: boolean, replaces?: string) {
    const p = toConfirm.find((x) => x.key === key);
    toConfirm = toConfirm.filter((x) => x.key !== key);
    if (!p) return;
    try {
      if (replaces) await forgetDevice(replaces);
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

  async function answer(fingerprint: string, accepts: boolean, replaces?: string) {
    try {
      if (replaces) await forgetDevice(replaces);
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

  function look(chosen: { language: Language; theme: Theme; large_text: boolean }) {
    language = speak(chosen.language, navigator.language);
    document.documentElement.lang = language;
    document.documentElement.classList.toggle("large", chosen.large_text);
    if (chosen.theme === "system") document.documentElement.removeAttribute("data-theme");
    else document.documentElement.setAttribute("data-theme", chosen.theme);
  }

  function setUp(customise: boolean) {
    setup = null;
    if (customise) tab = "settings";
  }

  function progress(t: Transfer): string {
    const seconds = secondsLeft(t);
    return seconds === null ? `${percentage(t)}%` : `${percentage(t)}% · ${texts.transfer.left(seconds)} · ${readableSize(t.speed)}/s`;
  }
</script>

{#key language}
{#if failedToStart}
<div class="app">
  <main class="page">
    <h1>{texts.identityUnreadable.title}</h1>
    <div class="card" role="alert">
      <p>{said(failedToStart)}</p>
      <p>{texts.identityUnreadable.body}</p>
    </div>
  </main>
</div>
{:else}
{#snippet devicesOf(list: Neighbor[])}
  <div class="nests">
    {#each list as v (v.member ?? v.address)}
      <button class="nest" class:away={v.away} data-address={v.address} onclick={() => sendTo(v)}
        aria-label="{share.length > 0 ? texts.send.here : texts.send.file} · {v.name}, {v.away ? texts.away : v.member ? texts.near : v.address}">
        <span class="round"><Icon name={kindOf(v.name)} size={40} /></span>
        <span class="name">{v.name}</span>
        <span class="state" class:near={v.member && !v.away}>{v.away ? texts.away : v.member ? texts.near : v.address}</span>
      </button>
    {/each}
  </div>
{/snippet}

{#snippet closing(text: string, close: () => void, role: "alert" | "status")}
  <div class="card row" {role}>
    <span class="grow break">{said(text)}</span>
    <button class="btn btn-ghost" onclick={close}>{texts.close}</button>
  </div>
{/snippet}

<div class="app">
<div class="frame">
  {#if setup === null}
  <nav class="tabs" aria-label="Pombo-Correio">
    <div class="brand">Pombo-Correio</div>
    {#each TABS as name (name)}
      <button class="tab" aria-current={tab === name || (tab === "family" && name === "settings") ? "page" : undefined} onclick={() => (tab = name)}>
        <span class="drawing"><Icon name={name} /></span>
        <span>{texts.tabs[name]}{name === "files" && onTheMove ? ` (${onTheMove})` : ""}</span>
      </button>
    {/each}
    <div class="perch"><Pigeon width={180} /></div>
  </nav>
  {/if}

  <main class={setup !== null ? "" : tab === "send" && !neighbors.length ? "on-nothing" : `on-${tab}`}>
  <header class:sky={setup !== null || tab === "send"}>
    <div class="top">
      <div class="words">
        {#if setup}
          <h1>{texts.setup.title}</h1>
        {:else if tab === "send"}
          <h1>{neighbors.length ? texts.nearby.who : texts.nearby.empty}</h1>
          <p>{neighbors.length ? texts.nearby.pick : texts.nearby.noneBody}</p>
        {:else if tab === "files"}
          <h1>{asked.length || requests.length ? texts.transfer.mail : texts.tabs.files}</h1>
        {:else if tab === "family"}
          <button class="btn btn-ghost" style="margin-left: calc(-1 * var(--space-4))" onclick={() => (tab = "settings")}>
            <Icon name="back" size={20} />{texts.back}
          </button>
          <h1>{texts.myFamily.title}</h1>
          <p class="text-muted">{texts.myFamily.body}</p>
        {:else}
          <h1>{texts.tabs.settings}</h1>
        {/if}
      </div>
      {#if setup !== null || (tab === "send" && neighbors.length)}<Pigeon width={150} />{/if}
    </div>
  </header>

  <div class="page">
  {#if reception.state === "failed"}
    <div class="card" role="alert">
      <strong>{texts.notReceiving}</strong>
      <p class="text-muted">{said(reception.error)}</p>
    </div>
  {/if}

  {#if familyNews.length > 0 && tab !== "family"}
    <div class="card row" role="status">
      <span class="grow">{#each familyNews as line (line)}<span style="display: block">{line}</span>{/each}</span>
      <button class="btn btn-secondary" aria-label="{texts.look}: {texts.myFamily.title}" onclick={() => (tab = "family")}>{texts.look}</button>
    </div>
  {/if}

  {#if familyProblem && tab !== "family"}
    <div class="card row" role="alert">
      <span class="grow"><strong>{texts.family.problem}:</strong> {said(familyProblem)}</span>
      <button class="btn btn-secondary" onclick={() => (tab = "family")}>{texts.myFamily.title}</button>
    </div>
  {/if}

  {#if alert}{@render closing(alert, () => (alert = ""), "alert")}{/if}

  {#each asked as a (a.id)}
    <div class="card question" role="alert">
      <Pigeon width={104} />
      <h2>{texts.asked.title(a.name, a.file, readableSize(a.size))}</h2>
      <p class="text-muted">{texts.asked.body}</p>
      <div class="choices">
        <button class="btn btn-primary btn-big" onclick={() => answerFile(a.id, "yes")}>{texts.asked.yes}</button>
        <button class="btn btn-secondary" onclick={() => answerFile(a.id, "no")}>{texts.asked.no}</button>
        <button class="btn btn-secondary" onclick={() => answerFile(a.id, "yes_for_a_while")}>{texts.asked.yesForAWhile}</button>
      </div>
    </div>
  {/each}

  {#snippet matches(number: string, plain: string, go: (replaces?: string) => void)}
    {@const old = older[number]}
    {#each old ?? [] as o (o)}
      <button class="btn btn-primary btn-big" onclick={() => go(o)}>{(old?.length ?? 0) > 1 ? texts.replaced.sameOf(o) : texts.replaced.same}</button>
    {/each}
    {#if old?.length}
      <button class="btn btn-secondary" onclick={() => go()}>{texts.replaced.another}</button>
      <p class="text-muted" style="flex: 1 1 100%; margin: 0">{texts.replaced.old}</p>
    {:else if old}
      <button class="btn btn-primary btn-big" onclick={() => go()}>{plain}</button>
    {/if}
  {/snippet}

  {#each requests as p (p.fingerprint)}
    <div class="card question" role="alert">
      <h2>{texts.request.title(p.name, p.file, readableSize(p.size))}</h2>
      <p class="text-muted">{texts.request.body}</p>
      <div class="safety-number">{p.safety_number}</div>
      <div class="choices">
        {@render matches(p.safety_number, texts.request.yes, (replaces) => answer(p.fingerprint, true, replaces))}
        <button class="btn btn-secondary" onclick={() => answer(p.fingerprint, false)}>{texts.request.no}</button>
      </div>
    </div>
  {/each}

  {#each toConfirm as p (p.key)}
    <div class="card question" role="alert">
      <h2>{p.changed || older[p.safety_number]?.length ? texts.confirm.changedTitle(p.name) : texts.confirm.title(p.name)}</h2>
      <p class="text-muted">{p.changed || older[p.safety_number]?.length ? texts.confirm.changedBody : texts.confirm.body}</p>
      <div class="safety-number">{p.safety_number}</div>
      <div class="choices">
        {@render matches(p.safety_number, texts.confirm.yes, (replaces) => decide(p.key, true, replaces))}
        <button class="btn btn-secondary" onclick={() => decide(p.key, false)}>{texts.confirm.no}</button>
      </div>
    </div>
  {/each}

  {#each onMobileData as p (p.key)}
    <div class="card question" role="alert">
      <h2>{texts.mobileData.title(p.file, readableSize(p.size))}</h2>
      <p class="text-muted">{texts.mobileData.body(p.name)}</p>
      <div class="choices">
        <button class="btn btn-primary btn-big" onclick={() => tryAgain(p.key, true)}>{texts.mobileData.yes}</button>
        <button class="btn btn-secondary" onclick={() => tryAgain(p.key, false)}>{texts.mobileData.no}</button>
      </div>
    </div>
  {/each}

  {#each waiting as p (p.key)}
    <div class="card question" role="alert">
      <h2>{texts.waiting.title(p.name)}</h2>
      <p class="text-muted">{texts.waiting.body}</p>
      <div class="safety-number">{p.my_number}</div>
      <div class="choices">
        <button class="btn btn-primary btn-big" onclick={() => tryAgain(p.key, true)}>{texts.waiting.yes}</button>
        <button class="btn btn-secondary" onclick={() => tryAgain(p.key, false)}>{texts.waiting.no}</button>
      </div>
    </div>
  {/each}

  {#if newer}
    <div class="card" role="status">
      <h2>{texts.update.title(newer.version)}</h2>
      {#if newer.notes}<p class="text-muted" style="white-space: pre-line">{newer.notes}</p>{/if}
      {#if !newer.installs}
        <p>{texts.update.bySystem}</p>
      {:else if newer.stage !== "offered"}
        <p>{texts.update[newer.stage]}</p>
      {/if}
      {#if newer.stage === "offered"}
        <div class="choices">
          {#if newer.installs}
            <button class="btn btn-primary" onclick={() => update(true)}>{texts.update.install}</button>
          {/if}
          <button class="btn btn-secondary" onclick={() => update(false)}>{texts.update.later}</button>
        </div>
      {/if}
    </div>
  {/if}

  {#if notice}{@render closing(notice, () => (notice = ""), "status")}{/if}

  {#if share.length > 0 && tab === "send"}
    <div class="card row">
      <div class="grow break">
        <div class="card-title">{share.length === 1 ? share[0].name : texts.send.files(share.length)}</div>
        <div class="card-meta text-muted">{texts.send.where}</div>
      </div>
      <button class="btn btn-ghost" onclick={() => (share = [])}>{texts.cancel}</button>
    </div>
  {/if}

  {#if setup}
    <Setup view={setup} onDone={setUp} />
  {:else if setup === undefined}
    <p class="text-muted" role="status">{texts.settings.reception.starting}</p>
  {:else if tab === "send"}
    {#if relatives.length > 0}{@render devicesOf(relatives)}{/if}
    {#if !neighbors.length}<div class="empty"><Pigeon width={230} letter={false} /></div>{/if}
    {#if inFamily}
      <button class="dashed" onclick={() => (tab = "family")}><Icon name="plus" size={20} />{texts.nearby.addDevice}</button>
    {/if}
    <div class="row">
      <h2 class="grow">{texts.nearby.title}</h2>
      <button class="btn btn-secondary" onclick={() => search()} disabled={searching}>
        {searching ? texts.nearby.searching : texts.nearby.search}
      </button>
    </div>
    {#if strangers.length > 0}
      {@render devicesOf(strangers)}
    {:else if neighbors.length > 0}
      <p class="text-muted">{texts.nearby.noneBody}</p>
    {/if}
    {#if inFamily}<Guests {hasRelay} onFamily={() => (tab = "family")} />{/if}
    {#if !inFamily}
      <button class="btn btn-primary btn-big" onclick={() => (tab = "family")}>{texts.nearby.setUpFamily}</button>
    {/if}

  {:else if tab === "files"}
    {#if transfers.length === 0 && asked.length + requests.length === 0}
      <div class="empty">
        <Pigeon width={210} letter={false} />
        <h2>{texts.transfer.none}</h2>
        <p>{texts.transfer.noneBody}</p>
        <button class="btn btn-primary btn-big" onclick={() => (tab = "send")}>{texts.transfer.first}</button>
      </div>
    {:else}
      <div class="list">
        {#each transfers as t (t.key)}
          <div class="card" class:flight={t.status === "running"}>
            {#if t.status === "running"}
              <div class="path" style="--done: {percentage(t) / 100}">
                <div class="flying"><Pigeon width={72} /></div>
                <div class="bar" role="progressbar" aria-label={t.file} aria-valuenow={percentage(t)}>
                  <div style="width: {percentage(t)}%"></div>
                </div>
              </div>
            {/if}
            <div class="row">
              <div class="grow">
                <div class="card-title truncate">{t.file}</div>
                {#if t.size > 0}<div class="card-meta text-muted">{readableSize(t.size)}</div>{/if}
              </div>
              {#if t.status === "running" || t.status === "waiting" || t.status === "kept"}
                <button class="btn btn-ghost" aria-label="{texts.cancel} {t.file}" onclick={() => cancel(t.key)}>{texts.cancel}</button>
              {/if}
              {#if t.status !== "running"}<span class="tag">{texts.transfer.status[t.status]}</span>{/if}
            </div>
            {#if t.status === "running"}<p class="card-meta">{progress(t)}</p>{/if}
            {#if t.detail}
              <div class="card-meta text-muted {t.status === 'done' ? 'truncate' : 'break'}">{said(t.detail)}</div>
            {/if}
            {#if t.canOpen}
              <button class="btn btn-secondary" aria-label="{texts.openReceived} {t.file}" onclick={() => openFile(t.key)}>
                {texts.openReceived}
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

  {:else if tab === "family"}
    <Family bind:this={familyPanel} onChange={heed} {neighbors} />
  {:else}
    <Settings onLook={look} onFamily={() => (tab = "family")} number={me?.safety_number ?? ""} {reception} />
  {/if}
  </div>
  </main>
</div>
</div>
{/if}
{/key}
