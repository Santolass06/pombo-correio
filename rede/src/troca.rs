//! Convites para a família e troca de listas entre membros.
//!
//! O desenho está no PLANO («Inscrição, troca de listas e renovação»). A lista
//! vale por si (cada ato é assinado); a assinatura da entrega diz **quem** a
//! entrega, e só se responde ou junta o que vem de um membro não revogado —
//! senão um revogado pedia listas frescas, tirava-lhes a revogação e
//! renovava quem ainda não a conhece.

use std::{net::SocketAddr, path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Lista, Transporte, Pertenca, Rigor},
    identity::{Identity, PublicIdentity},
};

use crate::{
    familia::Familia,
    protocolo::{ListaEntregue, Proposito, Recusa, Recusado},
};

/// Maior corpo aceite num convite ou numa troca: o da lista e um pouco mais.
pub(crate) const LIMITE_DA_ENTREGA: usize = 17 << 20;

fn ler_lista(entregue: &ListaEntregue) -> Option<Lista> {
    let t: Transporte = serde_json::from_str(&entregue.lista).ok()?;
    // Dos atos, os que valerem: um estragado não estraga a troca toda.
    Lista::importar(t, Rigor::OQueValer).ok()
}

fn exportar(lista: &Lista) -> Result<String> {
    Ok(serde_json::to_string(&lista.exportar())?)
}

/// Um convite que chegou e se conferiu: falta a pessoa aceitar.
#[derive(Debug, Clone)]
pub struct Convite {
    /// Quem convida (o aparelho; o número dele é o que se compara).
    pub de: PublicIdentity,
    /// O nome, na lista, da chave de administração que assinou o convite.
    pub administrador: String,
    pub lista: Lista,
}

impl Convite {
    /// O início da raiz, como o painel o mostra.
    pub fn familia(&self) -> String {
        hex::encode(&self.lista.raiz()[..8])
    }
}

/// Confere um convite que chegou a `eu`. Não muda nada: aceitar é da pessoa.
///
/// O convite tem de vir assinado pela identidade de quem o entrega **e** por
/// uma chave de administração em funções na lista que traz: um ex-membro, ou
/// um revogado com uma cópia, não tem uma.
pub(crate) fn conferir_convite(
    eu: &PublicIdentity,
    familia: &Familia,
    entregue: &ListaEntregue,
) -> Result<Convite, Recusa> {
    let chave = entregue
        .chave_de_quem_convida(eu)
        .ok_or(Recusa::AssinaturaInvalida)?;
    if familia.lista().is_some() || familia.problema().is_some() {
        return Err(Recusa::JaEmFamilia);
    }
    let lista = ler_lista(entregue).ok_or(Recusa::AssinaturaInvalida)?;
    let nenhum = Default::default();
    let Some(administrador) = lista.administradores(&nenhum).remove(&chave) else {
        return Err(Recusa::AssinaturaInvalida);
    };
    if !matches!(
        lista.pertenca(&eu.fingerprint(), &nenhum),
        Pertenca::Membro { .. }
    ) {
        return Err(Recusa::AssinaturaInvalida);
    }
    Ok(Convite {
        de: entregue.de.clone(),
        administrador: crate::mostravel(&administrador),
        lista,
    })
}

/// Atende uma troca: junta a lista que chegou e devolve a deste aparelho. `None`
/// quando não há nada a trocar (sem família, de outra, ou de quem não é
/// membro): responde-se sem lista, e não se junta nada.
pub(crate) fn atender_troca(eu: &Identity, familia: &Familia, entregue: &ListaEntregue) -> Result<Option<ListaEntregue>, Recusa> {
    if !entregue.confere(Proposito::Troca, &eu.public()) {
        return Err(Recusa::AssinaturaInvalida);
    }
    let Some(minha) = familia.lista() else { return Ok(None) };
    let Some(deles) = ler_lista(entregue) else { return Ok(None) };
    if deles.raiz() != minha.raiz() {
        return Ok(None);
    }
    match minha.pertenca(&entregue.de.fingerprint(), &familia.cumpridos()) {
        Pertenca::Membro { .. } => {}
        Pertenca::Revogado => return Err(Recusa::Revogado),
        Pertenca::Fora => return Ok(None),
    }
    // Gravar pode falhar (um `familia.json` com problema): a resposta segue
    // na mesma, que é o que o outro lado precisa.
    let _ = familia.juntar(&deles);
    let minha = familia.lista().unwrap_or(minha);
    let lista = exportar(&minha).map_err(|_| Recusa::Interno)?;
    Ok(Some(ListaEntregue::assinar(eu, Proposito::Troca, lista, &entregue.de)))
}

fn cliente_com(prazo: Duration) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(prazo)
        .build()?)
}

fn cliente() -> Result<reqwest::Client> {
    cliente_com(Duration::from_secs(30))
}

/// Prazo da troca inteira: vem depois de uma transferência que já acabou, e
/// não pode prender quem a fez (o terminal só sai depois dela).
const PRAZO_DA_TROCA: Duration = Duration::from_secs(5);

async fn recusa_de(resposta: reqwest::Response) -> Option<Recusa> {
    resposta.json::<Recusado>().await.ok().map(|r| r.codigo)
}

/// A identidade de quem está em `endereco`, para comparar o número antes de
/// o convidar.
pub async fn identidade_em(endereco: SocketAddr) -> Result<PublicIdentity> {
    cliente_com(Duration::from_secs(10))?
        .get(format!("http://{endereco}/identidade"))
        .send()
        .await
        .context("não consegui falar com esse aparelho")?
        .json()
        .await
        .context("esse aparelho não respondeu como um Pombo-Correio")
}

/// Como acabou um convite.
#[derive(Debug, PartialEq, Eq)]
pub enum Convidado {
    /// Entregue: falta aceitar no outro aparelho.
    Entregue,
    /// O outro aparelho já está numa família.
    JaEmFamilia,
}

/// Inscreve `destino` (se ainda não estiver) com a chave de administração
/// deste aparelho e manda-lhe o convite, em `endereco`. Quem chama já
/// comparou o número de segurança de `destino` com o que ele mostra.
pub async fn convidar(
    eu: &Identity,
    familia: &Familia,
    caminho_admin: &Path,
    endereco: SocketAddr,
    destino: &PublicIdentity,
) -> Result<Convidado> {
    let mut lista = familia
        .lista()
        .context("este aparelho não está em nenhuma família")?;
    let chave = familia
        .minha_chave(caminho_admin)
        .context("este aparelho não tem chave de administração desta família")?;
    // A inscrição assina-se numa cópia, e só se grava com o «sim» do outro
    // lado: um aparelho que já tem família, ou que não responde, não fica
    // na lista como membro que nunca entrou.
    let mut inscrito = false;
    match lista.pertenca(&destino.fingerprint(), &familia.cumpridos()) {
        Pertenca::Revogado => bail!(
            "esse aparelho foi revogado; para voltar precisa de outra identidade (reinstalar a app)"
        ),
        // Reenviar um convite a quem já está inscrito não assina outra vez.
        Pertenca::Membro { .. } => {}
        Pertenca::Fora => {
            let acao = pombo_correio_core::familia::Acao::Inscrever {
                impressao: destino.fingerprint(),
                nome: crate::mostravel(&destino.label),
            };
            if let Some(porque) = lista.porque_nao(&chave.publica(), &acao, &familia.cumpridos()) {
                bail!("{porque}");
            }
            lista.assinar(&chave, acao, crate::familia::relogio())?;
            inscrito = true;
        }
    }
    let corpo = ListaEntregue::convite(eu, &chave, exportar(&lista)?, destino);
    let resposta = cliente()?
        .post(format!("http://{endereco}/familia/convite"))
        .json(&corpo)
        .send()
        .await
        .context("o convite não chegou; nada mudou, e pode repetir-se")?;
    match resposta.status().as_u16() {
        200..=299 => {
            if inscrito {
                familia
                    .juntar(&lista)
                    .context("o convite foi entregue, mas a inscrição não se gravou aqui")?;
            }
            Ok(Convidado::Entregue)
        }
        _ => match recusa_de(resposta).await {
            Some(Recusa::JaEmFamilia) => Ok(Convidado::JaEmFamilia),
            Some(r) => bail!("{}", crate::textos::para_quem_envia(r)),
            None => bail!("o outro aparelho não aceitou o convite (versão diferente?)"),
        },
    }
}

/// Troca listas com `destino`, em `endereco` (depois de uma transferência, ou
/// na troca periódica). Devolve quantos atos novos chegaram. Antes, assina a
/// presença se for a altura. Sem família, ou se o destino não for membro,
/// não faz nada. Se o destino responder que **este** aparelho foi revogado,
/// é erro (diz-se).
pub async fn trocar(
    eu: &Identity,
    familia: &Familia,
    caminho_admin: &Path,
    endereco: SocketAddr,
    destino: &PublicIdentity,
) -> Result<usize> {
    let _ = familia.presenca(caminho_admin);
    let Some(minha) = familia.lista() else { return Ok(0) };
    if !matches!(minha.pertenca(&destino.fingerprint(), &familia.cumpridos()), Pertenca::Membro { .. }) {
        return Ok(0);
    }
    let corpo = ListaEntregue::assinar(eu, Proposito::Troca, exportar(&minha)?, destino);
    let resposta = cliente_com(PRAZO_DA_TROCA)?
        .post(format!("http://{endereco}/familia/troca"))
        .json(&corpo)
        .send()
        .await?;
    match resposta.status().as_u16() {
        200 => {}
        403 if recusa_de(resposta).await == Some(Recusa::Revogado) => {
            bail!("{}", crate::textos::para_quem_envia(Recusa::Revogado))
        }
        _ => return Ok(0),
    }
    let deles: ListaEntregue = resposta.json().await?;
    // A resposta tem de vir do destino a quem se enviou, e para este aparelho.
    if deles.de != *destino || !deles.confere(Proposito::Troca, &eu.public()) {
        bail!("a resposta da troca não veio do destino");
    }
    // Ler verifica cada ato (até 17 MiB): fora do executor, que serve também
    // as receções.
    let Some(lista) = tokio::task::spawn_blocking(move || ler_lista(&deles)).await? else {
        return Ok(0);
    };
    if lista.raiz() != minha.raiz() {
        return Ok(0);
    }
    familia.juntar(&lista)
}

/// Quando é a primeira volta da troca periódica, depois de arrancar.
pub const PRIMEIRA_TROCA: Duration = Duration::from_secs(30);
/// De quanto em quanto tempo se troca com os membros à vista.
pub const INTERVALO_DA_TROCA: Duration = Duration::from_secs(10 * 60);

/// Uma volta da troca periódica: procura na rede local, confere a identidade
/// de cada aparelho anunciado com a impressão do anúncio e troca com os que
/// são membros (ver «Revisão da inscrição» no PLANO). Devolve quantos atos
/// novos chegaram. Nenhuma falha pára a volta: salta-se esse aparelho.
pub async fn trocar_na_rede(eu: &Identity, familia: &Familia, caminho_admin: &Path) -> usize {
    if familia.lista().is_none() {
        return 0;
    }
    let minha = crate::descoberta::impressao_curta(&eu.public());
    let procura = tokio::task::spawn_blocking(move || {
        crate::descoberta::procurar(Duration::from_secs(3), Some(&minha))
    });
    let Ok(Ok(vistos)) = procura.await else {
        return 0;
    };
    trocar_com_os_vistos(eu, familia, caminho_admin, vistos).await
}

/// O resto da volta, sem o mDNS: só troca com quem apresenta a identidade
/// que o anúncio diz e é membro.
pub async fn trocar_com_os_vistos(
    eu: &Identity,
    familia: &Familia,
    caminho_admin: &Path,
    vistos: Vec<crate::descoberta::Descoberto>,
) -> usize {
    let Some(lista) = familia.lista() else {
        return 0;
    };
    let cumpridos = familia.cumpridos();
    let mut novos = 0;
    for d in vistos {
        let Some(anunciada) = d.impressao else {
            continue;
        };
        let Ok(quem) = identidade_em(d.endereco).await else {
            continue;
        };
        if crate::descoberta::impressao_curta(&quem) != anunciada
            || !matches!(
                lista.pertenca(&quem.fingerprint(), &cumpridos),
                Pertenca::Membro { .. }
            )
        {
            continue;
        }
        if let Ok(n) = trocar(eu, familia, caminho_admin, d.endereco, &quem).await {
            novos += n;
        }
    }
    novos
}

/// A troca periódica, para sempre: a primeira volta [`PRIMEIRA_TROCA`] depois
/// de arrancar, e depois a cada [`INTERVALO_DA_TROCA`]. Sem família numa volta
/// não faz nada (pode entrar-se numa a meio).
pub async fn trocar_periodicamente(
    eu: Identity,
    familia: std::sync::Arc<Familia>,
    caminho_admin: std::path::PathBuf,
) {
    tokio::time::sleep(PRIMEIRA_TROCA).await;
    loop {
        trocar_na_rede(&eu, &familia, &caminho_admin).await;
        tokio::time::sleep(INTERVALO_DA_TROCA).await;
    }
}

/// Aceita um convite: entra na família e fixa a raiz.
pub fn aceitar(familia: &Familia, convite: Convite) -> Result<()> {
    familia.seguir(convite.lista)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::familia::Fundacao;
    use pombo_correio_core::familia::Acao;

    fn pasta(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-troca-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Um administrador com família, em `d`.
    fn administrador(d: &Path) -> (Identity, Familia) {
        let eu = Identity::generate("Portátil");
        let f = Familia::carregar(d.join("familia.json"));
        f.criar(Fundacao::nova(&eu.public()).unwrap(), &d.join("administracao")).unwrap();
        (eu, f)
    }

    fn inscrever(f: &Familia, d: &Path, quem: &PublicIdentity) {
        let chave = f.minha_chave(&d.join("administracao")).unwrap();
        f.assinar(&chave, Acao::Inscrever { impressao: quem.fingerprint(), nome: quem.label.clone() }).unwrap();
    }

    #[test]
    fn um_convite_so_vale_assinado_para_quem_e_com_a_inscricao_dele() {
        let d = pasta("convite");
        let (a, fa) = administrador(&d);
        let n = Identity::generate("Tablet");
        let lista = || exportar(&fa.lista().unwrap()).unwrap();
        let chave = fa.minha_chave(&d.join("administracao")).unwrap();
        // Sem a inscrição de N na lista, não é convite.
        let sem = ListaEntregue::convite(&a, &chave, lista(), &n.public());
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &sem).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        inscrever(&fa, &d, &n.public());
        let bom = ListaEntregue::convite(&a, &chave, lista(), &n.public());
        let convite = conferir_convite(&n.public(), &Familia::nenhuma(), &bom).unwrap();
        assert_eq!(convite.de, a.public());
        assert_eq!(convite.administrador, "Portátil");
        assert_eq!(convite.familia().len(), 16);
        // Só com a identidade (um ex-membro com uma cópia), ou com uma chave
        // que não administra esta família, não é convite.
        let so_identidade = ListaEntregue::assinar(&a, Proposito::Convite, lista(), &n.public());
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &so_identidade).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        let estranha = ListaEntregue::convite(
            &a,
            &pombo_correio_core::familia::ChaveDeFamilia::gerar(),
            lista(),
            &n.public(),
        );
        assert_eq!(
            conferir_convite(&n.public(), &Familia::nenhuma(), &estranha).unwrap_err(),
            Recusa::AssinaturaInvalida
        );
        // Para outro aparelho, ou como troca, não serve.
        let outro = Identity::generate("Outro");
        assert!(conferir_convite(&outro.public(), &Familia::nenhuma(), &bom).is_err());
        let troca = ListaEntregue::assinar(&a, Proposito::Troca, lista(), &n.public());
        assert!(conferir_convite(&n.public(), &Familia::nenhuma(), &troca).is_err());
        // Quem já está numa família diz que já está.
        let (_, ja) = administrador(&pasta("convite-ja"));
        assert_eq!(conferir_convite(&n.public(), &ja, &bom).unwrap_err(), Recusa::JaEmFamilia);
        // Aceitar entra na família.
        let fn_ = Familia::nenhuma();
        aceitar(&fn_, convite).unwrap();
        assert!(fn_.lista().is_some());
    }

    #[test]
    fn a_troca_so_se_faz_entre_membros() {
        let d = pasta("troca");
        let (a, fa) = administrador(&d);
        let n = Identity::generate("Tablet");
        let lista = || exportar(&fa.lista().unwrap()).unwrap();
        // N ainda não é membro: A não troca com ele.
        let de_n = |l: String| ListaEntregue::assinar(&n, Proposito::Troca, l, &a.public());
        assert!(atender_troca(&a, &fa, &de_n(lista())).unwrap().is_none());
        // Inscrito, troca, e a resposta vem assinada por A para N.
        inscrever(&fa, &d, &n.public());
        let resposta = atender_troca(&a, &fa, &de_n(lista())).unwrap().unwrap();
        assert!(resposta.confere(Proposito::Troca, &n.public()));
        // Revogado, recusa-se e não se junta nada.
        let chave = fa.minha_chave(&d.join("administracao")).unwrap();
        fa.assinar(&chave, Acao::Revogar { impressao: n.public().fingerprint(), nome: "Tablet".into() }).unwrap();
        assert_eq!(atender_troca(&a, &fa, &de_n(lista())).unwrap_err(), Recusa::Revogado);
        // Assinada por outro, ou para outro, não confere.
        let intruso = Identity::generate("Intruso");
        let falsa = ListaEntregue::assinar(&intruso, Proposito::Troca, lista(), &n.public());
        assert_eq!(atender_troca(&a, &fa, &falsa).unwrap_err(), Recusa::AssinaturaInvalida);
    }
}
