//! O painel da família: o retrato para mostrar e as ações de quem administra.
//!
//! A app e o terminal usam os dois isto; só diferem em como o mostram. Os nomes
//! saem já limpos ([`crate::mostravel`]): vêm de atos que outros assinaram.

use std::path::Path;

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Acao, Chave, ChaveDeFamilia, Impressao, Lista, Pertenca},
    identity::PublicIdentity,
    raiz,
};
use serde::Serialize;

use crate::{
    familia::{Familia, carregar_administracao, gravar_administracao},
    mostravel,
};

/// Um administrador em funções.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminVisto {
    /// A chave pública, em hexadecimal.
    pub chave: String,
    pub nome: String,
    /// É a chave de administração deste aparelho.
    pub este: bool,
}

/// Um pedido de retirada.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PedidoVisto {
    pub id: String,
    /// Quem pediu.
    pub autor: String,
    /// Quem sai: a chave (hexadecimal) e o nome.
    pub visado: String,
    pub nome: String,
    pub cancelado: bool,
    /// Horas que faltam para valer neste aparelho; `None` se já vale ou foi
    /// cancelado.
    pub falta_horas: Option<u64>,
    /// É contra este aparelho: pode cancelá-lo.
    pub contra_mim: bool,
}

/// Um aparelho da lista.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Aparelho {
    /// A impressão digital completa, em hexadecimal.
    pub impressao: String,
    pub nome: String,
    /// É este aparelho.
    pub este: bool,
}

/// Uma linha do registo de ações. A frase faz-se em quem mostra.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Linha {
    /// Segundos desde 1970, pelo relógio de quem assinou: só para mostrar.
    pub quando: u64,
    /// Quem assinou: o nome do administrador, ou `None` se foi a raiz.
    pub autor: Option<String>,
    /// `nomear`, `inscrever`, `revogar`, `validade`, `retirar`,
    /// `pedir_retirada`, `cancelar_retirada` ou `desconhecida` (as presenças
    /// não aparecem).
    pub acao: &'static str,
    /// Sobre quem: um nome; na validade, os dias ou `nunca`.
    pub alvo: String,
}

/// O retrato da família, para mostrar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Painel {
    /// O início da chave da raiz: identifica a família à vista.
    pub familia: String,
    /// Dias que a lista ainda vale neste aparelho; `None` se não expira.
    pub resta_dias: Option<u64>,
    /// A validade escolhida, em dias; `None` é nunca.
    pub validade: Option<u32>,
    pub administradores: Vec<AdminVisto>,
    pub pedidos: Vec<PedidoVisto>,
    pub membros: Vec<Aparelho>,
    pub revogados: Vec<Aparelho>,
    /// Do mais recente para o mais antigo.
    pub registo: Vec<Linha>,
    /// Este aparelho é administrador em funções.
    pub administro: bool,
}

const DIA: u64 = 24 * 60 * 60;

/// Lê um ficheiro da raiz de `leitor`, no máximo o tamanho que um pode ter.
pub fn ler_raiz_de(leitor: impl std::io::Read) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    leitor.take(raiz::MAIOR_FICHEIRO as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > raiz::MAIOR_FICHEIRO {
        bail!("não é um ficheiro da raiz (grande demais)");
    }
    Ok(bytes)
}

/// Lê o ficheiro da raiz em `caminho`: só um ficheiro normal (abrir um FIFO
/// prendia o programa).
pub fn ler_ficheiro_da_raiz(caminho: &Path) -> Result<Vec<u8>> {
    let tipo = std::fs::metadata(caminho).with_context(|| format!("não consegui abrir {}", caminho.display()))?;
    if !tipo.is_file() {
        bail!("{} não é um ficheiro da raiz", caminho.display());
    }
    let ficheiro = std::fs::File::open(caminho).with_context(|| format!("não consegui abrir {}", caminho.display()))?;
    ler_raiz_de(ficheiro).with_context(|| caminho.display().to_string())
}

fn nome_da_acao(acao: &Acao) -> &'static str {
    match acao {
        Acao::Nomear { .. } => "nomear",
        Acao::Inscrever { .. } => "inscrever",
        Acao::Revogar { .. } => "revogar",
        Acao::Validade { .. } => "validade",
        Acao::Retirar { .. } => "retirar",
        Acao::PedirRetirada { .. } => "pedir_retirada",
        Acao::CancelarRetirada { .. } => "cancelar_retirada",
        Acao::Presenca => "presenca",
        Acao::Desconhecida => "desconhecida",
    }
}

/// O nome com que a raiz nomeou cada administrador, também os que já saíram.
fn nomes_dos_administradores(lista: &Lista) -> std::collections::BTreeMap<Chave, String> {
    lista
        .registo()
        .into_iter()
        .filter_map(|e| match &e.acao {
            Acao::Nomear { admin, nome } if e.autor == lista.raiz() => Some((*admin, mostravel(nome))),
            _ => None,
        })
        .collect()
}

impl Familia {
    /// A chave de administração deste aparelho, se for desta família.
    pub fn minha_chave(&self, caminho_admin: &Path) -> Option<ChaveDeFamilia> {
        carregar_administracao(caminho_admin, &self.lista()?.raiz())
    }

    /// O retrato para mostrar; `None` sem família. `eu` marca este aparelho.
    pub fn painel(&self, caminho_admin: &Path, eu: &PublicIdentity) -> Option<Painel> {
        let lista = self.lista()?;
        let cumpridos = self.cumpridos();
        let minha = self.minha_chave(caminho_admin).map(|k| k.publica());
        let nomes = nomes_dos_administradores(&lista);
        let nome_de = |k: &Chave| nomes.get(k).cloned().unwrap_or_else(|| hex::encode(&k[..4]));
        let administradores: Vec<AdminVisto> = lista
            .administradores(&cumpridos)
            .into_iter()
            .map(|(k, nome)| AdminVisto { chave: hex::encode(k), nome: mostravel(&nome), este: Some(k) == minha })
            .collect();
        let pedidos = lista
            .pedidos()
            .into_iter()
            .map(|p| {
                let falta = if p.cancelado { None } else { self.falta(&p.id).filter(|f| !f.is_zero()) };
                PedidoVisto {
                    id: hex::encode(p.id),
                    autor: nome_de(&p.autor),
                    visado: hex::encode(p.admin),
                    nome: mostravel(&p.nome),
                    cancelado: p.cancelado,
                    falta_horas: falta.map(|f| f.as_secs().div_ceil(3600)),
                    contra_mim: !p.cancelado && Some(p.admin) == minha,
                }
            })
            .collect();
        let este = eu.fingerprint();
        let aparelho = |i: &Impressao, nome: &str| Aparelho { impressao: hex::encode(i), nome: mostravel(nome), este: *i == este };
        let membros = lista.membros(&cumpridos).iter().map(|(i, n)| aparelho(i, n)).collect();
        let revogados_set = lista.revogados(&cumpridos);
        let mut revogados: Vec<Aparelho> = Vec::new();
        for e in lista.registo() {
            if let Acao::Revogar { impressao, nome } = &e.acao
                && revogados_set.contains(impressao)
                && !revogados.iter().any(|a| a.impressao == hex::encode(impressao))
            {
                revogados.push(aparelho(impressao, nome));
            }
        }
        let registo = lista
            .registo()
            .into_iter()
            .rev()
            // As presenças são uma por semana e por administrador: encheriam o
            // registo sem dizer nada a quem o lê.
            .filter(|e| !matches!(e.acao, Acao::Presenca))
            .map(|e| {
                let autor = (e.autor != lista.raiz()).then(|| nome_de(&e.autor));
                let alvo = match &e.acao {
                    Acao::Nomear { nome, .. }
                    | Acao::Inscrever { nome, .. }
                    | Acao::Revogar { nome, .. }
                    | Acao::Retirar { nome, .. }
                    | Acao::PedirRetirada { nome, .. } => mostravel(nome),
                    Acao::Validade { dias } => dias.map_or_else(|| "nunca".into(), |d| d.to_string()),
                    Acao::CancelarRetirada { pedido } => {
                        lista.pedidos().into_iter().find(|p| p.id == *pedido).map_or_else(String::new, |p| mostravel(&p.nome))
                    }
                    Acao::Presenca | Acao::Desconhecida => String::new(),
                };
                Linha { quando: e.quando, autor, acao: nome_da_acao(&e.acao), alvo }
            })
            .collect();
        Some(Painel {
            familia: hex::encode(&lista.raiz()[..8]),
            resta_dias: self.resta().map(|r| r.as_secs().div_ceil(DIA)),
            validade: lista.dias_de_validade(&cumpridos),
            administro: administradores.iter().any(|a| a.este),
            administradores,
            pedidos,
            membros,
            revogados,
            registo,
        })
    }

    /// A raiz a partir do código em papel, se for a desta família.
    pub fn raiz_do_papel(&self, codigo: &str) -> Result<ChaveDeFamilia> {
        let chave = raiz::de_papel(codigo)?;
        if !self.e_a_raiz(&chave.publica()) {
            bail!("é uma raiz válida, mas de outra família");
        }
        Ok(chave)
    }

    /// Confere, sem palavra-passe, que o ficheiro é a raiz desta família.
    pub fn conferir_ficheiro_da_raiz(&self, bytes: &[u8]) -> Result<()> {
        if !self.e_a_raiz(&raiz::raiz_do_ficheiro(bytes)?) {
            bail!("esse ficheiro é a raiz de outra família");
        }
        Ok(())
    }

    /// A raiz a partir do ficheiro cifrado, se for a desta família.
    pub fn raiz_do_ficheiro(&self, bytes: &[u8], palavra_passe: &str) -> Result<ChaveDeFamilia> {
        self.conferir_ficheiro_da_raiz(bytes)?;
        Ok(raiz::decifrar(bytes, palavra_passe)?)
    }

    fn chave_de_quem_administra(&self, caminho_admin: &Path) -> Result<ChaveDeFamilia> {
        self.minha_chave(caminho_admin).context("este aparelho não tem chave de administração desta família")
    }

    /// Com a raiz, nomeia este aparelho (`nome`) administrador: gera a chave,
    /// grava-a em `caminho_admin` e assina. É a recuperação de um aparelho de
    /// administração perdido.
    pub fn nomear_este(&self, raiz: &ChaveDeFamilia, nome: &str, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let cumpridos = self.cumpridos();
        if self.minha_chave(caminho_admin).is_some_and(|k| lista.administradores(&cumpridos).contains_key(&k.publica())) {
            bail!("este aparelho já é administrador");
        }
        let nova = ChaveDeFamilia::gerar();
        let acao = Acao::Nomear { admin: nova.publica(), nome: mostravel(nome) };
        // Antes de gravar a chave: se não fizer nada, não fica nada em disco.
        if let Some(porque) = lista.porque_nao(&raiz.publica(), &acao, &cumpridos) {
            bail!("{porque}");
        }
        // A lista primeiro: se falhar, não fica uma chave que ninguém nomeou
        // (nem por cima de uma antiga). Se depois falhar a chave, fica um
        // administrador sem chave, que a raiz retira.
        self.assinar(raiz, acao)?;
        gravar_administracao(caminho_admin, &lista.raiz(), &nova)
            .context("este aparelho foi nomeado, mas a chave não ficou gravada; retira-o com a raiz e nomeia de novo")
    }

    /// Retira o administrador `admin`: com a `raiz`, na hora; sem ela, um
    /// pedido assinado pela chave deste aparelho, que espera 48 h.
    pub fn retirar(&self, admin: &Chave, raiz: Option<&ChaveDeFamilia>, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let nome = lista.administradores(&self.cumpridos()).remove(admin).context("não é administrador")?;
        let mantem = lista.atos_de(admin);
        match raiz {
            Some(raiz) => self.assinar(raiz, Acao::Retirar { admin: *admin, nome, mantem }),
            None => {
                let eu = self.chave_de_quem_administra(caminho_admin)?;
                self.assinar(&eu, Acao::PedirRetirada { admin: *admin, nome, mantem })
            }
        }
    }

    /// Cancela os pedidos abertos contra `visado`: com a `raiz`, contra
    /// qualquer um; sem ela, só contra este aparelho (e `visado` é ignorado).
    /// Devolve quantos cancelou.
    pub fn cancelar_pedidos(&self, visado: &Chave, raiz: Option<&ChaveDeFamilia>, caminho_admin: &Path) -> Result<usize> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        let (chave, visado) = match raiz {
            Some(raiz) => (ChaveDeFamilia::de_bytes(raiz.bytes()), *visado),
            None => {
                let eu = self.chave_de_quem_administra(caminho_admin)?;
                let k = eu.publica();
                (eu, k)
            }
        };
        let abertos: Vec<_> = lista.pedidos().into_iter().filter(|p| !p.cancelado && p.admin == visado).collect();
        for p in &abertos {
            self.assinar(&chave, Acao::CancelarRetirada { pedido: p.id })?;
        }
        Ok(abertos.len())
    }

    /// Revoga um membro, para sempre, com a chave deste aparelho.
    pub fn revogar(&self, impressao: &Impressao, caminho_admin: &Path) -> Result<()> {
        let lista = self.lista().context("este aparelho não está em nenhuma família")?;
        // Revogar quem já o foi recusa-se no `porque_nao`, como os outros atos inúteis.
        let nome = match lista.pertenca(impressao, &self.cumpridos()) {
            Pertenca::Membro { nome } => nome,
            Pertenca::Revogado => String::new(),
            Pertenca::Fora => bail!("não é membro desta família"),
        };
        let eu = self.chave_de_quem_administra(caminho_admin)?;
        self.assinar(&eu, Acao::Revogar { impressao: *impressao, nome })
    }

    /// Muda a validade da lista: um dos `VALIDADES`, ou `None` (nunca).
    pub fn mudar_validade(&self, dias: Option<u32>, caminho_admin: &Path) -> Result<()> {
        let eu = self.chave_de_quem_administra(caminho_admin)?;
        self.assinar(&eu, Acao::Validade { dias })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::familia::Fundacao;
    use pombo_correio_core::identity::Identity;

    struct Casa {
        pasta: std::path::PathBuf,
        familia: Familia,
        raiz: ChaveDeFamilia,
        eu: PublicIdentity,
    }

    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.pasta);
        }
    }

    impl Casa {
        fn nova(nome: &str) -> Self {
            let pasta = std::env::temp_dir().join(format!("pombo-painel-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&pasta);
            let eu = Identity::generate("Portátil").public();
            let familia = Familia::carregar(pasta.join("familia.json"));
            let fundacao = Fundacao::nova(&eu).unwrap();
            let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
            familia.criar(fundacao, &pasta.join("administracao")).unwrap();
            Self { pasta, familia, raiz, eu }
        }

        fn admin(&self) -> std::path::PathBuf {
            self.pasta.join("administracao")
        }

        fn painel(&self) -> Painel {
            self.familia.painel(&self.admin(), &self.eu).unwrap()
        }
    }

    #[test]
    fn o_painel_de_uma_familia_nova() {
        let c = Casa::nova("nova");
        let p = c.painel();
        assert!(p.administro);
        assert_eq!(p.administradores.len(), 1);
        assert!(p.administradores[0].este);
        assert_eq!(p.membros.len(), 1);
        assert!(p.membros[0].este);
        assert_eq!(p.validade, Some(90));
        assert_eq!(p.resta_dias, Some(90));
        // O registo, do mais recente: inscrever este aparelho, nomear pela raiz.
        let acoes: Vec<_> = p.registo.iter().map(|l| (l.acao, l.autor.is_none())).collect();
        assert_eq!(acoes, [("inscrever", false), ("nomear", true)]);
    }

    #[test]
    fn revogar_e_validade_aparecem_no_painel_e_no_registo() {
        let c = Casa::nova("revogar");
        let outro = Identity::generate("Tablet").public();
        let eu = c.familia.minha_chave(&c.admin()).unwrap();
        c.familia
            .assinar(&eu, Acao::Inscrever { impressao: outro.fingerprint(), nome: "Tablet\u{202e}".into() })
            .unwrap();
        c.familia.revogar(&outro.fingerprint(), &c.admin()).unwrap();
        assert!(c.familia.revogar(&outro.fingerprint(), &c.admin()).is_err(), "revogar duas vezes");
        assert!(c.familia.revogar(&[9; 32], &c.admin()).is_err(), "quem não é membro");
        c.familia.mudar_validade(Some(365), &c.admin()).unwrap();
        assert!(c.familia.mudar_validade(Some(7), &c.admin()).is_err(), "validade que não existe");
        let p = c.painel();
        assert_eq!(p.membros.len(), 1);
        assert_eq!(p.revogados.len(), 1);
        // O nome sai limpo, sem o carácter que vira o texto.
        assert!(!p.revogados[0].nome.contains('\u{202e}'));
        assert_eq!(p.validade, Some(365));
        assert_eq!(p.registo[0].acao, "validade");
        assert_eq!(p.registo[0].alvo, "365");
        assert_eq!(p.registo[1].acao, "revogar");
    }

    #[test]
    fn retirar_e_cancelar_pelo_painel() {
        let c = Casa::nova("retirar");
        // Um segundo administrador, nomeado pela raiz noutra pasta de dados.
        let outra = c.pasta.join("outro");
        std::fs::create_dir_all(&outra).unwrap();
        c.familia.nomear_este(&c.raiz, "Outro", &outra.join("administracao")).unwrap();
        assert!(c.familia.nomear_este(&c.raiz, "Outro", &c.admin()).is_err(), "já é administrador");
        let p = c.painel();
        assert_eq!(p.administradores.len(), 2);
        let visado: Chave = hex::decode(&p.administradores.iter().find(|a| !a.este).unwrap().chave).unwrap().try_into().unwrap();

        // Um pedido, à espera; o visado cancela-o.
        c.familia.retirar(&visado, None, &c.admin()).unwrap();
        let p = c.painel();
        assert_eq!(p.pedidos.len(), 1);
        assert!(p.pedidos[0].falta_horas.is_some_and(|h| h == 48));
        assert!(!p.pedidos[0].contra_mim);
        let visto_pelo_visado = c.familia.painel(&outra.join("administracao"), &c.eu).unwrap();
        assert!(visto_pelo_visado.pedidos[0].contra_mim);
        assert_eq!(c.familia.cancelar_pedidos(&[0; 32], None, &outra.join("administracao")).unwrap(), 1);
        assert!(c.painel().pedidos[0].cancelado);

        // Com a raiz, na hora.
        c.familia.retirar(&visado, Some(&c.raiz), &c.admin()).unwrap();
        assert_eq!(c.painel().administradores.len(), 1);
        assert_eq!(c.painel().registo[0].acao, "retirar");
    }

    #[test]
    fn nomear_que_nao_grava_a_lista_nao_deixa_chave_orfa() {
        let c = Casa::nova("orfa");
        // Um ato estragado no ficheiro: a lista não se grava por cima.
        let caminho = c.pasta.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        // A inscrição (estragar a nomeação deixava sem família, e o erro seria outro).
        let i = g["lista"]["atos"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["corpo"].as_str().unwrap().contains("\"inscrever\""))
            .unwrap();
        let assinatura = g["lista"]["atos"][i]["assinatura"].as_str().unwrap().to_string();
        let trocada = format!("{}{}", if assinatura.starts_with('0') { '1' } else { '0' }, &assinatura[1..]);
        g["lista"]["atos"][i]["assinatura"] = trocada.into();
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();
        let familia = Familia::carregar(caminho);
        assert!(familia.problema().is_some_and(|p| p.contains("não valem")));
        let outra = c.pasta.join("outro-administracao");
        assert!(familia.nomear_este(&c.raiz, "Outro", &outra).is_err());
        assert!(!outra.exists(), "ficou uma chave que a lista não tem");
    }

    #[test]
    fn a_raiz_so_vale_se_for_desta_familia() {
        let c = Casa::nova("raiz");
        let papel = raiz::para_papel(&c.raiz).join(" ");
        assert!(c.familia.raiz_do_papel(&papel).is_ok());
        let outra = raiz::para_papel(&ChaveDeFamilia::gerar()).join(" ");
        assert!(c.familia.raiz_do_papel(&outra).unwrap_err().to_string().contains("outra família"));
        let ficheiro = raiz::cifrar(&c.raiz, "uma frase qualquer de teste");
        assert!(c.familia.raiz_do_ficheiro(&ficheiro, "uma frase qualquer de teste").is_ok());
        assert!(c.familia.raiz_do_ficheiro(&ficheiro, "errada").is_err());
        let alheio = raiz::cifrar(&ChaveDeFamilia::gerar(), "x");
        assert!(c.familia.conferir_ficheiro_da_raiz(&alheio).is_err());
    }

    #[test]
    fn ler_o_ficheiro_da_raiz_tem_limite() {
        assert!(ler_raiz_de(&[0u8; raiz::MAIOR_FICHEIRO][..]).is_ok());
        assert!(ler_raiz_de(&[0u8; raiz::MAIOR_FICHEIRO + 1][..]).is_err());
        assert!(ler_ficheiro_da_raiz(&std::env::temp_dir()).is_err(), "uma pasta");
    }
}
