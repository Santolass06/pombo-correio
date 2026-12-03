<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    aoAcontecer,
    cancelar,
    aceitarAparelho,
    desistirDoEnvio,
    recusarAparelho,
    retomarEnvio,
    dispositivos,
    eAndroid,
    enviarAndroid,
    enviarFicheiro,
    enviarPartilhados,
    estadoDaRececao,
    identidade,
    partilhaPendente,
    pendencias,
    tamanhoLegivel,
    familiaVista,
    type Eu,
    type Evento,
    type Partilhado,
    type Vizinho,
  } from "./lib/api";
  import Familia from "./lib/Familia.svelte";
  import { juntar, type Rececao } from "./lib/rececao";
  import { textos } from "./lib/textos";
  import { aplicar, type Transferencia } from "./lib/transferencias";

  let eu = $state<Eu | null>(null);
  let vizinhos = $state<Vizinho[]>([]);
  let aProcurar = $state(false);
  let rececao = $state<Rececao>({ estado: "a_arrancar" });
  let transferencias = $state<Transferencia[]>([]);
  let aba = $state<"dispositivos" | "transferencias" | "familia" | "definicoes">("dispositivos");
  /** O `familia.json` não se lê ou não se segue: fica à vista em todas as abas. */
  let problemaDaFamilia = $state<string | null>(null);
  /** Sobe a cada convite que chega, para a aba Família se atualizar. */
  let convites = $state(0);
  let tema = $state<"auto" | "light" | "dark">("auto");
  let aviso = $state("");
  /** Fica até a pessoa o fechar: os avisos passageiros não lhe passam por cima. */
  let alerta = $state("");
  /** Envios parados até se comparar o número de segurança do destino. */
  let porConfirmar = $state<Extract<Evento, { tipo: "por_confirmar" }>[]>([]);
  /** Envios parados até o destino aceitar este aparelho. */
  let aEspera = $state<Extract<Evento, { tipo: "a_espera_de_aceitacao" }>[]>([]);
  /** Aparelhos por aceitar que quiseram enviar para cá; um por aparelho. */
  let pedidos = $state<Extract<Evento, { tipo: "pedido" }>[]>([]);
  /** Ficheiros que outra app partilhou para cá e ainda não têm destino. */
  let partilha = $state<Partilhado[]>([]);

  const emCurso = $derived(transferencias.filter((t) => t.estado === "a_correr"));

  onMount(() => {
    let vivo = true;
    const parar = { fn: () => {} };

    (async () => {
      // Primeiro ouvir, depois perguntar: ao contrário, o que acontecesse entre
      // as duas coisas perdia-se.
      const off = await aoAcontecer(trata);
      if (!vivo) return off();
      parar.fn = off;
      const agora = await estadoDaRececao();
      rececao = juntar(rececao, agora);
      // Os cartões à espera de uma pessoa sobrevivem a recarregar a janela.
      for (const p of await pendencias()) trata(p);
      eu = await identidade();
      problemaDaFamilia = (await familiaVista()).problema;
      procurar();
      verPartilha();
    })().catch((erro) => (aviso = String(erro)));

    // Uma partilha com a app já aberta não remonta nada: o Android traz a
    // atividade à frente e a WebView volta a ficar visível. É o único aviso que
    // temos de que há coisa nova à espera.
    document.addEventListener("visibilitychange", aoVoltar);

    // Re-procura periódica: a descoberta mDNS não é instantânea, e um
    // dispositivo que só liga a app depois de nós não apareceria até se carregar
    // em "Procurar". Enquanto estamos no ecrã de dispositivos, refresca-se em
    // silêncio para a lista se ir preenchendo sozinha.
    const timer = setInterval(() => {
      if (aba === "dispositivos" && !aProcurar) procurar(true);
    }, 4000);

    return () => {
      vivo = false;
      clearInterval(timer);
      document.removeEventListener("visibilitychange", aoVoltar);
      parar.fn();
    };
  });

  function aoVoltar() {
    if (document.visibilityState === "visible") verPartilha();
  }

  /** Pergunta ao Rust se outra app partilhou ficheiros para cá. */
  async function verPartilha() {
    try {
      const nova = await partilhaPendente();
      if (nova.length === 0) return;
      partilha = nova;
      // Quem partilhou já escolheu o *quê*; o que falta é o *para onde*.
      aba = "dispositivos";
      procurar(true);
    } catch (erro) {
      aviso = String(erro);
    }
  }

  function trata(e: Evento) {
    if (e.tipo === "rececao") {
      rececao = juntar(rececao, e);
      return;
    }

    if (e.tipo === "convite") {
      aba = "familia";
      convites++;
      return;
    }

    if (e.tipo === "alerta") {
      alerta = e.texto;
      return;
    }

    // Um envio à espera tem um cartão só, por destino; o motivo pode mudar
    // (comparado o número, falta ser aceite), e o cartão novo substitui o antigo.
    if (e.tipo === "por_confirmar" || e.tipo === "a_espera_de_aceitacao") {
      porConfirmar = porConfirmar.filter((p) => p.chave !== e.chave);
      aEspera = aEspera.filter((p) => p.chave !== e.chave);
      if (e.tipo === "por_confirmar") porConfirmar = [...porConfirmar, e];
      else aEspera = [...aEspera, e];
      return;
    }

    if (e.tipo === "pedido") {
      pedidos = [...pedidos.filter((p) => p.impressao !== e.impressao), e];
      return;
    }

    if (e.tipo === "destino") {
      aviso = `A falar com ${e.nome}`;
      return;
    }

    const mudou = aplicar(transferencias, e);
    transferencias = mudou.transferencias;
    if (e.tipo === "oferta") aba = "transferencias";
    if (mudou.aviso) aviso = mudou.aviso;
  }

  async function procurar(quieto = false) {
    // Uma refrescagem em silêncio não acende o "À procura...", para a lista não
    // piscar de 4 em 4 segundos; só o pedido explícito do utilizador o faz.
    if (!quieto) aProcurar = true;
    try {
      vizinhos = await dispositivos();
    } catch (erro) {
      if (!quieto) aviso = String(erro);
    } finally {
      aProcurar = false;
    }
  }

  async function enviarPara(destino: Vizinho) {
    try {
      if (partilha.length > 0) {
        // Só se larga a partilha depois de aceite: se o destino não estiver
        // disponível, os ficheiros continuam à espera para se tentar outro.
        await enviarPartilhados(destino, partilha);
        partilha = [];
        return;
      }
      if (eAndroid()) {
        // O seletor abre-se do lado do Rust; devolve logo, o envio segue por eventos.
        await enviarAndroid(destino);
        return;
      }
      const escolhido = await open({ multiple: false, title: "O que queres enviar?" });
      if (typeof escolhido !== "string") return;
      await enviarFicheiro(escolhido, destino);
    } catch (erro) {
      aviso = String(erro);
    }
  }

  async function decidir(chave: string, iguais: boolean) {
    const p = porConfirmar.find((x) => x.chave === chave);
    porConfirmar = porConfirmar.filter((x) => x.chave !== chave);
    if (!p) return;
    try {
      if (iguais) await retomarEnvio(chave, p.numero_seguranca);
      else await desistirDoEnvio(chave);
    } catch (erro) {
      aviso = String(erro);
    }
  }

  async function tentarDeNovo(chave: string, sim: boolean) {
    aEspera = aEspera.filter((x) => x.chave !== chave);
    try {
      if (sim) await retomarEnvio(chave, null);
      else await desistirDoEnvio(chave);
    } catch (erro) {
      aviso = String(erro);
    }
  }

  // O cartão só sai depois de a decisão ficar feita: se a aceitação não gravar,
  // fica à vista para se tentar outra vez.
  async function responder(impressao: string, aceita: boolean) {
    try {
      if (aceita) {
        await aceitarAparelho(impressao);
        aviso = textos.pedido.aceite;
      } else await recusarAparelho(impressao);
      pedidos = pedidos.filter((x) => x.impressao !== impressao);
    } catch (erro) {
      aviso = String(erro);
    }
  }

  function debito(t: Transferencia): string {
    return t.velocidade > 0 ? `${tamanhoLegivel(t.velocidade)}/s` : "";
  }

  function percentagem(t: Transferencia): number {
    return Math.round((t.feitos / Math.max(t.total, 1)) * 100);
  }

  function mudarTema() {
    tema = tema === "auto" ? "dark" : tema === "dark" ? "light" : "auto";
    const raiz = document.documentElement;
    if (tema === "auto") raiz.removeAttribute("data-theme");
    else raiz.setAttribute("data-theme", tema);
  }
</script>

<div class="app">
  <nav class="nav linha">
    <strong class="nav-brand">Pombo-Correio</strong>
    <button class="btn btn-ghost" onclick={mudarTema}>
      Tema: {tema === "auto" ? "automático" : tema === "dark" ? "escuro" : "claro"}
    </button>
  </nav>

  <div class="abas seg" role="tablist">
    <button
      class="seg-opt btn" role="tab" aria-selected={aba === "dispositivos"}
      onclick={() => (aba = "dispositivos")}>Dispositivos</button>
    <button
      class="seg-opt btn" role="tab" aria-selected={aba === "transferencias"}
      onclick={() => (aba = "transferencias")}>
      Transferências{emCurso.length ? ` (${emCurso.length})` : ""}
    </button>
    <button
      class="seg-opt btn" role="tab" aria-selected={aba === "familia"}
      onclick={() => (aba = "familia")}>{textos.familia.aba}</button>
    <button
      class="seg-opt btn" role="tab" aria-selected={aba === "definicoes"}
      onclick={() => (aba = "definicoes")}>Definições</button>
  </div>

  {#if rececao.estado === "falhou"}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>Este dispositivo não está a receber.</strong>
      <div class="card-meta text-muted">{rececao.erro}</div>
    </div>
  {/if}

  {#if problemaDaFamilia && aba !== "familia"}
    <div class="card elev-sm linha" role="alert" style="margin-bottom: var(--space-4)">
      <span class="cresce"><strong>{textos.familia.problema}:</strong> {problemaDaFamilia}</span>
      <button class="btn btn-ghost" onclick={() => (aba = "familia")}>{textos.familia.aba}</button>
    </div>
  {/if}

  {#if alerta}
    <div class="card elev-sm linha" role="alert" style="margin-bottom: var(--space-4)">
      <span class="cresce">{alerta}</span>
      <button class="btn btn-ghost" onclick={() => (alerta = "")}>Fechar</button>
    </div>
  {/if}

  {#each porConfirmar as p (p.chave)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      {#if p.mudou}
        <strong>{textos.confirmar.mudouTitulo(p.nome)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{textos.confirmar.mudouCorpo}</p>
      {:else}
        <strong>{textos.confirmar.titulo(p.nome)}</strong>
        <p class="text-muted" style="margin:var(--space-1) 0">{textos.confirmar.corpo}</p>
      {/if}
      <div class="numero-seguranca">{p.numero_seguranca}</div>
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={() => decidir(p.chave, false)}>{textos.confirmar.nao}</button>
        <button class="btn btn-primary" onclick={() => decidir(p.chave, true)}>{textos.confirmar.sim}</button>
      </div>
    </div>
  {/each}

  {#each pedidos as p (p.impressao)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{textos.pedido.titulo(p.nome, p.ficheiro, tamanhoLegivel(p.tamanho))}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{textos.pedido.corpo}</p>
      <div class="numero-seguranca">{p.numero_seguranca}</div>
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={() => responder(p.impressao, false)}>{textos.pedido.nao}</button>
        <button class="btn btn-primary" onclick={() => responder(p.impressao, true)}>{textos.pedido.sim}</button>
      </div>
    </div>
  {/each}

  {#each aEspera as p (p.chave)}
    <div class="card elev-sm" role="alert" style="margin-bottom: var(--space-4)">
      <strong>{textos.aEspera.titulo(p.nome)}</strong>
      <p class="text-muted" style="margin:var(--space-1) 0">{textos.aEspera.corpo}</p>
      <div class="numero-seguranca">{p.meu_numero}</div>
      <div class="linha" style="margin-top: var(--space-3)">
        <span class="cresce"></span>
        <button class="btn btn-ghost" onclick={() => tentarDeNovo(p.chave, false)}>{textos.aEspera.nao}</button>
        <button class="btn btn-primary" onclick={() => tentarDeNovo(p.chave, true)}>{textos.aEspera.sim}</button>
      </div>
    </div>
  {/each}

  {#if aviso}
    <div class="card elev-sm linha" style="margin-bottom: var(--space-4)">
      <span class="cresce">{aviso}</span>
      <button class="btn btn-ghost" onclick={() => (aviso = "")}>Fechar</button>
    </div>
  {/if}

  {#if aba === "dispositivos"}
    {#if partilha.length > 0}
      <div class="card elev-sm linha" style="margin-bottom: var(--space-4)">
        <div class="cresce">
          <div class="card-title trunca">
            {partilha.length === 1 ? partilha[0].nome : `${partilha.length} ficheiros`}
          </div>
          <div class="card-meta text-muted">Escolhe para onde enviar.</div>
        </div>
        <button class="btn btn-ghost" onclick={() => (partilha = [])}>Cancelar</button>
      </div>
    {/if}

    <div class="linha" style="margin-bottom: var(--space-4)">
      <h2 class="cresce" style="margin:0">Os teus dispositivos</h2>
      <!-- Envolvido de propósito: passado direto, o `onclick` entrega o evento
           do rato como `quieto`, que sendo um objeto conta como verdadeiro — o
           botão nunca acendia "À procura..." e os erros morriam calados. -->
      <button class="btn btn-secondary" onclick={() => procurar()} disabled={aProcurar}>
        {aProcurar ? "À procura..." : "Procurar"}
      </button>
    </div>

    {#if vizinhos.length === 0}
      <div class="card elev-sm vazio">
        <h3>Ainda não há nenhum dispositivo à espera</h3>
        <p class="text-muted">
          Abre o Pombo-Correio noutro aparelho, na mesma rede. Aparece aqui sozinho.
        </p>
      </div>
    {:else}
      <div class="lista">
        {#each vizinhos as v (v.endereco)}
          <div class="card elev-sm linha">
            <div class="cresce">
              <div class="card-title trunca">{v.nome}</div>
              <div class="card-meta text-muted trunca">{v.endereco}</div>
            </div>
            <button class="btn btn-primary btn-block-mobile" onclick={() => enviarPara(v)}>
              {partilha.length > 0 ? "Enviar aqui" : "Enviar ficheiro"}
            </button>
          </div>
        {/each}
      </div>
    {/if}

  {:else if aba === "transferencias"}
    {#if transferencias.length === 0}
      <div class="card elev-sm vazio">
        <h3>Nada a acontecer</h3>
        <p class="text-muted">Os envios e as receções aparecem aqui.</p>
      </div>
    {:else}
      <div class="lista">
        {#each transferencias as t (t.chave)}
          <div class="card elev-sm">
            <div class="linha">
              <div class="cresce">
                <div class="card-title trunca">{t.ficheiro}</div>
                <div class="card-meta text-muted">{tamanhoLegivel(t.tamanho)}</div>
              </div>
              <span class="tag {t.estado === 'a_correr' || t.estado === 'pronto' ? 'tag-accent' : 'tag-outline'}">
                {t.estado === "pronto"
                  ? "Concluído"
                  : t.estado === "falhou"
                    ? "Falhou"
                    : t.estado === "cancelado"
                      ? "Cancelado"
                      : "A passar"}
              </span>
            </div>

            {#if t.estado === "a_correr"}
              <div class="barra" style="margin-top: var(--space-3)">
                <div style="width: {percentagem(t)}%"></div>
              </div>
              <div class="linha" style="margin-top: var(--space-2)">
                <div class="card-meta text-muted cresce">
                  {percentagem(t)}% · {t.feitos}/{t.total} blocos{debito(t) ? ` · ${debito(t)}` : ""}
                </div>
                <button class="btn btn-ghost" onclick={() => cancelar(t.chave)}>Cancelar</button>
              </div>
            {/if}

            {#if t.detalhe}
              <div class="card-meta text-muted trunca" style="margin-top: var(--space-2)">
                {t.detalhe}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

  {:else if aba === "familia"}
    <Familia aoMudar={(v) => (problemaDaFamilia = v.problema)} {vizinhos} recarregar={convites} />

  {:else}
    <h2 style="margin-top:0">Definições</h2>
    <div class="lista">
      <div class="card elev-sm">
        <div class="card-title">Este dispositivo</div>
        <div class="card-meta text-muted">{eu?.nome ?? "..."}</div>
      </div>

      <div class="card elev-sm">
        <div class="card-title">Número de segurança</div>
        <p class="text-muted" style="margin:var(--space-1) 0">
          Serve para confirmar, ao telefone, que é mesmo contigo que estão a falar.
        </p>
        <div class="numero-seguranca">{eu?.numero_seguranca ?? ""}</div>
      </div>

      <div class="card elev-sm">
        <div class="card-title">Receção</div>
        <div class="card-meta text-muted">
          {#if rececao.estado === "a_escuta"}
            À escuta na porta {rececao.porta}.
            {rececao.anunciado
              ? "Visível na rede local."
              : "Sem anúncio na rede — os outros têm de escrever o endereço."}
          {:else if rececao.estado === "falhou"}
            Parada: {rececao.erro}
          {:else}
            A arrancar...
          {/if}
        </div>
      </div>
    </div>
  {/if}
</div>
