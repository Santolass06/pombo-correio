<script lang="ts">
  import { onMount } from "svelte";
  import { slot } from "./timing";
  import {
    familyOpenFile,
    familyAcceptInvitation,
    familyRatePassword,
    familyCancel,
    familyBegin,
    familyConfirm,
    familyCreate,
    familyGiveUp,
    familyEnroll,
    familyAppointThis,
    familyWhoIs,
    familyRejectInvitation,
    familyRepair,
    familyRemove,
    familyRevoke,
    familyApprove,
    familyAsk,
    familyPromote,
    familySubstitute,
    familyTakeOver,
    familyHandOver,
    familyStop,
    familySuspend,
    familyLift,
    familyMembersSuspend,
    familyRevokeByName,
    familyLeave,
    familySuggest,
    familyRelay,
    familyRelayWho,
    familyValidity,
    familyView,
    type Root,
    type FamilyView,
    type Neighbor,
  } from "./api";
  import { dateOf, familyScreen, planned, sentence, type FamilyStep } from "./family";
  import { said, texts } from "./texts";

  let {
    onChange,
    neighbors = [],
  }: { onChange: (v: FamilyView) => void; neighbors?: Neighbor[] } = $props();

  const t = texts.family;
  const VALIDITIES = [30, 90, 365, null] as const;

  let view = $state<FamilyView | null>(null);
  let error = $state("");
  let notice = $state("");
  let busy = $state(false);

  let step = $state<FamilyStep>("start");
  const screen = $derived(familyScreen(view, step));
  let groups = $state<string[]>([]);
  let ask = $state<[number, number]>([1, 2]);
  let typed = $state<[string, string]>(["", ""]);
  let withFile = $state(false);
  let suggested = $state("");
  let password = $state("");
  let repeated = $state("");
  let weak = $state<string | null>(null);

  let needsRoot = $state<{ title: string; doIt: (r: Root) => Promise<FamilyView> } | null>(null);
  let source = $state<"paper" | "file">("paper");
  let rootCode = $state("");
  let fileReady = $state(false);
  let filePassword = $state("");

  let revoking = $state<string | null>(null);
  let nameToRevoke = $state("");
  let leaving = $state(false);
  let daysToWait = $state(7);
  const waitIsFine = $derived(Number.isInteger(daysToWait) && daysToWait > 1 && daysToWait < 31);

  let enrolling = $state<{ destination: Neighbor; name: string; number: string } | null>(null);

  let relayAddress = $state("");
  let relayFound = $state<{ address: string; number: string } | null>(null);

  const checkRelay = () =>
    run(async () => {
      const q = await familyRelayWho(relayAddress);
      relayFound = { address: q.name, number: q.safety_number };
    });

  const useRelay = () =>
    run(async () => {
      if (!relayFound) return;
      show(await familyRelay(relayFound.address, relayFound.number));
      relayFound = null;
      relayAddress = "";
    });

  const checkWhoIs = (destination: Neighbor) =>
    run(async () => {
      const q = await familyWhoIs(destination);
      enrolling = { destination, name: q.name, number: q.safety_number };
    });

  const enroll = () =>
    run(async () => {
      if (!enrolling) return;
      const { destination, name, number } = enrolling;
      show(await familyEnroll(destination, number));
      enrolling = null;
      notice = t.enroll.invited(name);
    });

  onMount(() => {
    refresh();
    return () => void familyGiveUp();
  });

  function show(v: FamilyView) {
    view = v;
    onChange(v);
  }

  export async function refresh() {
    try {
      show(await familyView());
    } catch (e) {
      error = String(e);
    }
  }

  async function run(f: () => Promise<void>) {
    error = "";
    revoking = null;
    busy = true;
    try {
      await f();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const begin = () =>
    run(async () => {
      const c = await familyBegin();
      groups = c.groups;
      ask = c.ask;
      typed = ["", ""];
      step = "code";
    });

  const confirm = () =>
    run(async () => {
      await familyConfirm(typed);
      groups = [];
      suggested = await familySuggest();
      step = "file";
    });

  async function rate() {
    weak = password ? await familyRatePassword(password) : null;
  }

  const create = () =>
    run(async () => {
      const r = await familyCreate(withFile ? password || suggested : null);
      if (!r) return;
      clearCreation();
      if (r.notice) notice = r.notice;
      show(r.view);
    });

  function clearCreation() {
    step = "start";
    groups = [];
    typed = ["", ""];
    withFile = false;
    suggested = password = repeated = "";
    weak = null;
  }

  async function giveUp() {
    clearCreation();
    await familyGiveUp();
  }

  const chosenPassword = $derived(password || suggested);
  const canCreate = $derived(
    !withFile || (password === "" ? repeated === suggested : repeated === password && !weak),
  );

  function withRoot(title: string, doIt: (r: Root) => Promise<FamilyView>) {
    needsRoot = { title, doIt };
    source = "paper";
    rootCode = filePassword = "";
    fileReady = false;
  }

  const pickFile = () =>
    run(async () => {
      fileReady = await familyOpenFile();
    });

  const useRoot = () =>
    run(async () => {
      if (!needsRoot) return;
      const root: Root =
        source === "paper"
          ? { kind: "paper", code: rootCode }
          : { kind: "file", password: filePassword };
      show(await needsRoot.doIt(root));
      closeRoot();
    });

  function closeRoot() {
    needsRoot = null;
    rootCode = filePassword = "";
    fileReady = false;
    void familyGiveUp();
  }

  const act = (f: () => Promise<FamilyView>) =>
    run(async () => {
      show(await f());
    });

  const confirmation = slot();

  function revoke(fingerprint: string) {
    if (revoking !== fingerprint) {
      revoking = fingerprint;
      confirmation.arm(8000, () => (revoking = null));
      return;
    }
    act(() => familyRevoke(fingerprint));
  }

  function revokeByName() {
    const name = nameToRevoke.trim();
    if (revoking !== `nome:${name}`) {
      revoking = `nome:${name}`;
      confirmation.arm(8000, () => (revoking = null));
      return;
    }
    nameToRevoke = "";
    act(() => familyRevokeByName(name));
  }

  function leave() {
    if (!leaving) {
      leaving = true;
      confirmation.arm(8000, () => (leaving = false));
      return;
    }
    leaving = false;
    act(familyLeave);
  }

  const repair = () =>
    run(async () => {
      const [v, copy] = await familyRepair();
      show(v);
      notice = t.repaired(copy);
    });
</script>

{#if view?.problem}
  <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
    <strong>{t.problem}</strong>
    <div class="card-meta text-muted">{said(view.problem)}</div>
    {#if view.panel}
      <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={busy} onclick={repair}>
        {t.repair}
      </button>
    {/if}
  </div>
{/if}

{#if error}
  <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
    <span class="grow">{said(error)}</span>
    <button class="btn btn-ghost" onclick={() => (error = "")}>{texts.close}</button>
  </div>
{/if}

{#if notice}
  <div class="card elev-sm row" role="alert" style="margin-bottom: var(--space-4)">
    <span class="grow">{said(notice)}</span>
    <button class="btn btn-ghost" onclick={() => (notice = "")}>{texts.close}</button>
  </div>
{/if}

{#if needsRoot}
  <div class="card elev-sm" style="margin-bottom: var(--space-4)">
    <div class="card-title">{t.root.title}: {needsRoot.title}</div>
    <div class="row" style="margin: var(--space-3) 0">
      <button class="btn {source === 'paper' ? 'btn-secondary' : 'btn-ghost'}" aria-pressed={source === "paper"} onclick={() => (source = "paper")}>
        {t.root.paper}
      </button>
      <button class="btn {source === 'file' ? 'btn-secondary' : 'btn-ghost'}" aria-pressed={source === "file"} onclick={() => (source = "file")}>
        {t.root.file}
      </button>
    </div>
    {#if source === "paper"}
      <label class="card-meta text-muted" for="root-code">{t.root.code}</label>
      <textarea
        id="root-code" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
        bind:value={rootCode}></textarea>
    {:else}
      <button class="btn btn-secondary" onclick={pickFile} disabled={busy}>{t.root.choose}</button>
      {#if fileReady}
        <p class="card-meta text-muted">{t.root.chosen}</p>
        <label class="card-meta text-muted" for="file-password">{t.root.password}</label>
        <input id="file-password" class="input" type="password" autocomplete="off" bind:value={filePassword} />
      {/if}
    {/if}
    <div class="row" style="margin-top: var(--space-3)">
      <span class="grow card-meta text-muted">{busy && source === "file" ? t.root.opening : ""}</span>
      <button class="btn btn-ghost" onclick={closeRoot}>{t.giveUp}</button>
      <button
        class="btn btn-primary" onclick={useRoot}
        disabled={busy || (source === "paper" ? !rootCode.trim() : !fileReady || !filePassword)}>
        {t.root.continue}
      </button>
    </div>
  </div>
{/if}

{#if view && screen !== "panel" && screen !== "unknown"}
  {#each view.invitations as c (c.fingerprint)}
    <div class="card elev-sm" style="margin-bottom: var(--space-4)">
      <div class="card-title">{t.invitation.title(c.name)}</div>
      <p class="text-muted">{c.admin === null ? t.invitation.fromMember(c.family, dateOf(c.updated)) : t.invitation.from(c.admin, c.family, dateOf(c.updated))}</p>
      <p class="text-muted">{t.invitation.body}</p>
      <div class="safety-number">{c.safety_number}</div>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" disabled={busy}
          onclick={() => act(() => familyRejectInvitation(c.fingerprint))}>{t.invitation.reject}</button>
        <button class="btn btn-primary" disabled={busy}
          onclick={() => act(() => familyAcceptInvitation(c.fingerprint))}>{t.invitation.accept}</button>
      </div>
    </div>
  {/each}
  {#if screen === "no_family" || screen === "problem"}
    <div class="card elev-sm empty">
      <h2>{t.noFamily.title}</h2>
      <p class="text-muted">{t.noFamily.body}</p>
      <button class="btn btn-primary" onclick={begin} disabled={busy || !!view.problem}>
        {t.noFamily.create}
      </button>
    </div>
  {:else if screen === "root_code"}
    <div class="card elev-sm">
      <div class="card-title">{t.code.title}</div>
      <p class="text-muted">{t.code.body}</p>
      <ol class="groups">
        {#each groups as g, i (i)}
          <li><span class="text-muted">{i + 1}</span> <code>{g}</code></li>
        {/each}
      </ol>
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={() => (step = "confirm")}>{t.code.written}</button>
      </div>
    </div>
  {:else if screen === "confirm_paper"}
    <div class="card elev-sm">
      <div class="card-title">{t.confirm.title}</div>
      {#each ask as n, i (n)}
        <label class="card-meta text-muted" for="group-{i}">{t.confirm.group(n)}</label>
        <input
          id="group-{i}" class="input" autocomplete="off" spellcheck="false" autocapitalize="characters"
          maxlength="7" bind:value={typed[i]} />
      {/each}
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={confirm} disabled={busy || !typed[0] || !typed[1]}>
          {t.confirm.button}
        </button>
      </div>
    </div>
  {:else}
    <div class="card elev-sm">
      <div class="card-title">{t.file.title}</div>
      <p class="text-muted">{t.file.body}</p>
      <label class="row"><input type="checkbox" bind:checked={withFile} /> {t.file.want}</label>
      {#if withFile}
        <p class="card-meta text-muted">{t.file.suggested}</p>
        <div class="safety-number">{suggested}</div>
        <label class="card-meta text-muted" for="new-password">{t.file.password}</label>
        <input
          id="new-password" class="input" type="password" autocomplete="new-password" placeholder={suggested}
          bind:value={password} oninput={rate} />
        {#if weak}<p class="card-meta text-muted">{said(weak)}</p>{/if}
        <label class="card-meta text-muted" for="password-again">{t.file.repeat}</label>
        <input id="password-again" class="input" type="password" autocomplete="new-password" bind:value={repeated} />
        {#if repeated && repeated !== chosenPassword}<p class="card-meta text-muted">{t.file.different}</p>{/if}
      {/if}
      <div class="row" style="margin-top: var(--space-3)">
        <span class="grow"></span>
        <button class="btn btn-ghost" onclick={giveUp}>{t.giveUp}</button>
        <button class="btn btn-primary" onclick={create} disabled={busy || !canCreate}>
          {busy ? t.file.creating : t.file.create}
        </button>
      </div>
    </div>
  {/if}
{:else if view?.panel}
  {@const p = view.panel}
  <div class="list">
    <div class="card elev-sm">
      <div class="card-title">{t.tab} {p.family}</div>
      {#if p.expired}
        <div class="card-meta" role="alert"><strong>{t.validity.expired}</strong></div>
      {:else}
        <div class="card-meta text-muted">
          {p.days_left === null ? t.validity.neverExpires : t.validity.remaining(p.days_left)}
        </div>
        {#if p.expires_soon}<div class="card-meta" role="alert"><strong>{t.validity.soon(p.days_left ?? 0)}</strong></div>{/if}
      {/if}
      {#if p.validity === null}<div class="card-meta text-muted">{t.validity.neverWarning}</div>{/if}
      {#if screen === "unknown"}
        <div class="card-meta" role="alert"><strong>{t.unknown}</strong></div>
        {#if !p.i_administer}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow"></span>
            <button class="btn {leaving ? 'btn-primary' : 'btn-ghost'}" disabled={busy} onclick={leave}>
              {leaving ? t.leaveConfirm : t.leave}
            </button>
          </div>
        {/if}
      {/if}
      <div class="card-meta text-muted">{t.others}</div>
      {#if p.i_administer}
        <div class="row" style="margin-top: var(--space-3)">
          <span class="card-meta text-muted grow">{t.validity.title}</span>
          {#each VALIDITIES as d (d)}
            <button
              class="btn {p.validity === d ? 'btn-secondary' : 'btn-ghost'}"
              aria-pressed={p.validity === d} disabled={busy || p.validity === d} onclick={() => act(() => familyValidity(d))}>
              {t.validity.option(d)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="card elev-sm">
      <div class="card-title">{t.relay.title}</div>
      <div class="card-meta text-muted">{p.relay ? t.relay.inUse(p.relay.address) : t.relay.none}</div>
      {#if p.relay}<div class="safety-number">{p.relay.safety_number}</div>{/if}
      {#if p.i_administer}
        {#if relayFound}
          <p class="text-muted">{t.relay.compare(relayFound.address)}</p>
          <div class="safety-number">{relayFound.number}</div>
          <div class="row" style="margin-top: var(--space-3)">
            <span class="grow"></span>
            <button class="btn btn-ghost" onclick={() => (relayFound = null)}>{t.giveUp}</button>
            <button class="btn btn-primary" disabled={busy} onclick={useRelay}>{t.relay.equal}</button>
          </div>
        {:else}
          <details class="card-meta" style="margin-top: var(--space-2)">
            <summary>{t.relay.setUp}</summary>
            <ol style="padding-left: var(--space-4)">
              {#each t.relay.steps as step (step)}<li>{step}</li>{/each}
            </ol>
            <p>{t.relay.rented}</p>
          </details>
          <p class="card-meta text-muted">{t.relay.admit}</p>
          <code style="overflow-wrap: anywhere">pombo-relay --dir relay --family {p.code_for_relay}</code>
          <label class="card-meta" for="relay-address" style="display: block; margin-top: var(--space-3)">{t.relay.address}</label>
          <div class="row" style="margin-top: var(--space-1)">
            <input id="relay-address" class="input grow" autocomplete="off" spellcheck="false" placeholder={t.relay.example} bind:value={relayAddress} />
            {#if p.relay}
              <button class="btn btn-ghost" disabled={busy} onclick={() => act(() => familyRelay(null, ""))}>{t.relay.stop}</button>
            {/if}
            <button class="btn btn-secondary" disabled={busy || !relayAddress.trim()} onclick={checkRelay}>{t.relay.check}</button>
          </div>
        {/if}
      {/if}
    </div>

    <div class="card elev-sm">
      <div class="card-title">{t.admins}</div>
      {#each p.admins as a (a.key)}
        <div class="row" style="margin-top: var(--space-2)">
          <span class="grow truncate">{a.name} <code class="text-muted">{a.key.slice(0, 8)}</code>
            {#if a.this_one}<span class="tag tag-outline">{t.thisDevice}</span>{/if}</span>
          {#if !a.this_one && p.admins.length > 1}
            {#if p.i_administer}
              <button class="btn btn-ghost" disabled={busy} aria-label="{t.actions.requestRemoval} {a.name}" onclick={() => act(() => familyRemove(a.key, null))}>
                {t.actions.requestRemoval}
              </button>
            {/if}
            <button class="btn btn-ghost" disabled={busy} aria-label="{t.actions.removeNow} {a.name}"
              onclick={() => withRoot(a.name, (r) => familyRemove(a.key, r))}>{t.actions.removeNow}</button>
          {/if}
        </div>
      {/each}
      {#if p.standby.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">{t.standby}</div>
        {#each p.standby as a (a.key)}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow truncate">{a.name} <code class="text-muted">{a.key.slice(0, 8)}</code></span>
            <button class="btn btn-ghost" disabled={busy} aria-label="{t.actions.removeNow} {a.name}"
              onclick={() => withRoot(a.name, (r) => familyRemove(a.key, r))}>{t.actions.removeNow}</button>
          </div>
        {/each}
      {/if}
      {#if !p.i_administer}
        <button class="btn btn-secondary" style="margin-top: var(--space-3)" disabled={busy}
          onclick={() => withRoot(t.actions.appointThis, (r) => familyAppointThis(r))}>{t.actions.appointThis}</button>
      {/if}
    </div>

    <div class="card elev-sm">
      <div class="card-title">{t.leading.title}</div>
      <div class="card-meta text-muted">
        {!p.substitute ? t.leading.none : p.substitute.this_one ? t.leading.mine(p.substitute.days) : t.leading.named(p.substitute.name, p.substitute.days)}
      </div>
      {#if p.i_administer && p.asks.length > 0}
        <label class="row" style="margin-top: var(--space-2)">
          <span class="grow card-meta">{t.leading.days}</span>
          <input class="input" type="number" min="2" max="30" bind:value={daysToWait} />
        </label>
        {#each p.asks as a (a.fingerprint)}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow">{t.asksToLead(a.name)}</span>
            <button class="btn btn-secondary" disabled={busy}
              aria-label="{t.leading.promote}: {a.name}" onclick={() => act(() => familyPromote(a.fingerprint))}>{t.leading.promote}</button>
            <button class="btn btn-secondary" disabled={busy || !waitIsFine}
              aria-label="{t.leading.substitute}: {a.name}" onclick={() => act(() => familySubstitute(a.fingerprint, daysToWait))}>{t.leading.substitute}</button>
          </div>
        {/each}
      {/if}
      <div class="row" style="margin-top: var(--space-2)">
        <span class="grow"></span>
        {#if p.i_may_ask}
          <button class="btn btn-secondary" disabled={busy} aria-describedby="ask-note" onclick={() => act(familyAsk)}>{t.leading.ask}</button>
        {/if}
        {#if p.i_may_take_over}
          <button class="btn btn-secondary" disabled={busy} onclick={() => act(familyTakeOver)}>{t.leading.takeOver}</button>
        {/if}
        {#if p.substitute && p.i_administer && !p.substitute.this_one}
          <button class="btn btn-ghost" disabled={busy} onclick={() => act(() => familySubstitute(null, 7))}>{t.leading.remove}</button>
          <button class="btn btn-ghost" disabled={busy} onclick={() => act(() => familyHandOver(null))}>{t.leading.handOver}</button>
        {:else if p.substitute && !p.i_administer}
          <button class="btn btn-ghost" disabled={busy}
            onclick={() => withRoot(t.leading.handOverWithRoot, (r) => familyHandOver(r))}>{t.leading.handOverWithRoot}</button>
        {/if}
      </div>
      {#if p.i_may_ask}<div id="ask-note" class="card-meta text-muted">{t.leading.askNote}</div>{/if}
    </div>

    {#if p.requests.length > 0}
      <div class="card elev-sm">
        <div class="card-title">{t.requests}</div>
        {#if p.requests.some((x) => x.asked === "removal")}<div class="card-meta text-muted">{t.onlyRootRemoves}</div>{/if}
        {#each p.requests as x (x.id)}
          <div class="row" style="margin-top: var(--space-2)">
            <span class="grow">
              {planned(x, t)}:
              <span class="text-muted">{x.cancelled ? t.cancelled : x.not_applicable ? t.noLongerApplies : x.hours_left !== null ? t.hoursLeft(x.hours_left) : t.alreadyValid}</span>
            </span>
            {#if x.against_me}
              <button class="btn btn-primary" disabled={busy} onclick={() => act(() => familyCancel(null, null))}>
                {t.actions.cancel}
              </button>
            {:else if x.can_stop}
              <button class="btn btn-primary" disabled={busy}
                aria-label="{t.leading.stop}: {planned(x, t)}" onclick={() => act(() => familyStop(x.id))}>{t.leading.stop}</button>
            {:else if x.asked === "removal" && !x.cancelled && !x.not_applicable}
              <button class="btn btn-ghost" disabled={busy}
                aria-label="{t.actions.cancelWithRoot} {x.name}" onclick={() => withRoot(x.name, (r) => familyCancel(x.target_admin, r))}>{t.actions.cancelWithRoot}</button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.members}</div>
      {#each p.members as m (m.fingerprint)}
        <div class="row" style="margin-top: var(--space-2)">
          <span class="grow truncate">{m.name}
            {#if m.this_one}<span class="tag tag-outline">{t.thisDevice}</span>{/if}
            {#if m.admin_of}<span class="tag tag-outline">{t.administers(m.admin_of)}</span>{/if}
            {#if m.suspended}<span class="tag tag-outline">{t.suspended}</span>{/if}</span>
          {#if m.let_in_by !== null && p.i_administer}
            <button class="btn btn-primary" disabled={busy}
              aria-label="{t.actions.approve} {m.name}" onclick={() => act(() => familyApprove(m.fingerprint))}>{t.actions.approve}</button>
          {/if}
          {#if m.suspended?.can_lift}
            <button class="btn btn-ghost" disabled={busy}
              aria-label="{t.actions.lift}: {m.name}" onclick={() => act(() => familyLift(m.fingerprint, null))}>{t.actions.lift}</button>
          {:else if m.suspended}
            <button class="btn btn-ghost" disabled={busy}
              aria-label="{t.actions.liftWithRoot}: {m.name}" onclick={() => withRoot(m.name, (r) => familyLift(m.fingerprint, r))}>{t.actions.liftWithRoot}</button>
          {:else if p.i_may_suspend && !m.this_one}
            <button class="btn btn-ghost" disabled={busy}
              aria-label="{t.actions.suspend} {m.name}" onclick={() => act(() => familySuspend(m.fingerprint))}>{t.actions.suspend}</button>
          {/if}
          {#if p.i_administer && !m.this_one}
            <button class="btn {revoking === m.fingerprint ? 'btn-primary' : 'btn-ghost'}" disabled={busy}
              aria-label={revoking === m.fingerprint ? t.actions.revokeConfirm(m.name) : `${t.actions.revoke} ${m.name}`} onclick={() => revoke(m.fingerprint)}>
              {revoking === m.fingerprint ? t.actions.revokeConfirm(m.name) : t.actions.revoke}
            </button>
          {/if}
        </div>
        {#if m.let_in_by !== null}
          <div class="card-meta text-muted">{t.letInBy(m.let_in_by)}</div>
        {/if}
        {#if m.suspended}
          <div class="card-meta text-muted" role={m.this_one ? "alert" : undefined}>
            {t.suspendedBy(m.suspended.by, dateOf(m.suspended.since))}{#if m.this_one}{" "}{t.thisSuspended}{/if}
          </div>
        {/if}
        {#if revoking === m.fingerprint}
          <div class="card-meta text-muted">
            {m.admin_of ? t.actions.revokeAdmin(m.admin_of) : t.actions.revokeNote}
          </div>
        {/if}
      {/each}
      {#if p.members_total > p.members.length}
        <div class="card-meta text-muted">{t.membersCut(p.members.length, p.members_total)}</div>
        {#if p.i_administer}
          <label class="card-meta text-muted" for="revoke-name">{t.revokeByName}</label>
          <div class="row">
            <input id="revoke-name" class="input grow" autocomplete="off" spellcheck="false"
              bind:value={nameToRevoke} />
            <button class="btn {revoking === `nome:${nameToRevoke.trim()}` ? 'btn-primary' : 'btn-ghost'}"
              disabled={busy || !nameToRevoke.trim()} onclick={revokeByName}>
              {revoking === `nome:${nameToRevoke.trim()}` ? t.actions.revokeConfirm(nameToRevoke.trim()) : t.actions.revoke}
            </button>
          </div>
        {/if}
      {/if}
      {#if p.i_administer}
        <label class="row" style="margin-top: var(--space-3)">
          <input type="checkbox" class="switch" checked={p.members_suspend} disabled={busy}
            onchange={(e) => { const on = e.currentTarget.checked; void act(() => familyMembersSuspend(on)); }} />
          <span class="grow">{t.membersSuspend}</span>
        </label>
        <div class="card-meta text-muted">{t.membersSuspendNote}</div>
      {/if}
      {#each p.revoked.filter((r) => r.admin_of) as r (r.fingerprint)}
        <div class="card-meta text-muted">{t.revokedAdministers(r.name, r.admin_of ?? "")}</div>
      {/each}
      {#if p.revoked.length > 0}
        <div class="card-meta text-muted" style="margin-top: var(--space-3)">
          {t.revoked}: {p.revoked.map((r) => r.name).join(", ")}
          {#if p.revoked_total > p.revoked.length}{t.revokedCut(p.revoked_total - p.revoked.length)}{/if}
        </div>
      {/if}
    </div>

    {#if p.i_may_let_in}
      <div class="card elev-sm">
        <div class="card-title">{t.enroll.title}</div>
        {#if !p.i_administer}<p class="card-meta text-muted">{t.enroll.asMember}</p>{/if}
        {#if enrolling}
          <p class="text-muted">{t.enroll.compare(enrolling.name)}</p>
          <div class="safety-number">{enrolling.number}</div>
          <div class="row" style="margin-top: var(--space-3)">
            <span class="grow"></span>
            <button class="btn btn-ghost" onclick={() => (enrolling = null)}>{t.giveUp}</button>
            <button class="btn btn-primary" disabled={busy} onclick={enroll}>{t.enroll.equal}</button>
          </div>
        {:else}
          <p class="card-meta text-muted">{t.enroll.body}</p>
          {#each neighbors.filter((v) => !v.away) as v (v.address)}
            <div class="row" style="margin-top: var(--space-2)">
              <span class="grow truncate">{v.name}</span>
              <button class="btn btn-ghost" disabled={busy} aria-label="{t.enroll.title}: {v.name}" onclick={() => checkWhoIs(v)}>{t.enroll.title}</button>
            </div>
          {:else}
            <p class="card-meta text-muted">{t.enroll.none}</p>
          {/each}
        {/if}
      </div>
    {/if}

    <div class="card elev-sm">
      <div class="card-title">{t.logTitle}</div>
      {#if p.log_total > p.log.length}
        <div class="card-meta text-muted">{t.logCut(p.log.length, p.log_total)}</div>
      {/if}
      {#each p.log as l, i (i)}
        <div class="card-meta" style="margin-top: var(--space-1)">
          <span class="text-muted">{dateOf(l.when)}</span> {sentence(l, t.log)}
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .groups {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(7.5em, 1fr));
    gap: var(--space-2);
    list-style: none;
    padding: 0;
    margin: var(--space-3) 0 0;
  }
  .groups code {
    font-size: 1.1em;
    letter-spacing: 0.05em;
  }
</style>
