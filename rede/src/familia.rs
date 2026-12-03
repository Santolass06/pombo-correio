//! A lista da família neste aparelho: a que segue, desde quando vale, e o que
//! diz de cada aparelho.
//!
//! A lista em si (atos assinados, junção) está no `core`. Aqui conta-se a
//! validade, **no aparelho e por duração**: guarda-se quando a lista foi
//! recebida ou renovada e o maior instante já visto. O «agora» é o maior dos
//! dois, por isso um relógio posto para trás não estica a validade; posto para
//! a frente, encurta-a, que é o lado seguro.
//!
//! Expirada, a lista deixa de fazer membros; as revogações continuam. Nenhum
//! ato se apaga: as revogações vistas ficam para sempre.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Acao, Chave, ChaveDeFamilia, Lista, Pertenca, Rigor, Transporte},
    raiz,
    identity::PublicIdentity,
};
use serde::{Deserialize, Serialize};

const DIA: u64 = 24 * 60 * 60;
/// Maior `familia.json` que se lê ou grava. A lista só cresce (nenhum ato se
/// apaga) e cada ato tem um nome limitado: isto dá dezenas de milhares de atos.
/// Não é o limite dos registos de confiança, que não guardam revogações.
const LIMITE_DA_LISTA: u64 = 16 << 20;
/// De quanto em quanto se grava o maior instante visto só por se ter olhado
/// para a lista. Um relógio atrasado depois de um arranque ganha no máximo isto.
const GRAVAR_VISTO: u64 = 60 * 60;

/// Como fica em disco.
#[derive(Default, Clone, Serialize, Deserialize)]
struct Guardado {
    lista: Option<Transporte>,
    /// Segundos desde 1970, pelo relógio deste aparelho, em que a lista foi
    /// recebida ou renovada.
    renovada: u64,
    /// O maior instante que este aparelho já viu.
    maior_visto: u64,
}

struct Estado {
    lista: Option<Lista>,
    renovada: u64,
    maior_visto: u64,
    /// O `maior_visto` que está em disco.
    visto_gravado: u64,
}

impl Estado {
    fn guardado(&self) -> Guardado {
        Guardado {
            lista: self.lista.as_ref().map(Lista::exportar),
            renovada: self.renovada,
            maior_visto: self.maior_visto,
        }
    }

    /// O instante que conta: nunca anda para trás.
    fn agora(&mut self, sistema: u64) -> u64 {
        self.maior_visto = self.maior_visto.max(sistema);
        self.maior_visto
    }

    fn em_dia(&self, agora: u64) -> bool {
        let Some(lista) = &self.lista else { return false };
        match lista.dias_de_validade() {
            None => true,
            Some(dias) => agora.saturating_sub(self.renovada) <= u64::from(dias) * DIA,
        }
    }
}

fn relogio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub struct Familia {
    /// `None`: só em memória.
    caminho: Option<PathBuf>,
    estado: Mutex<Estado>,
    /// O `familia.json` existe mas não se conseguiu ler. Enquanto for assim
    /// não se escreve por cima (as revogações que lá estão perdiam-se de vez)
    /// e quem tem ecrã deve dizê-lo.
    problema: Option<String>,
}

impl Familia {
    /// Lê a lista. Em falta: sem família. Dos atos, ficam os que valerem — um
    /// ficheiro tocado não leva as revogações todas consigo. Se existir mas não
    /// se conseguir ler, fica-se sem família **e** com um [`Familia::problema`];
    /// se algum ato não valer, segue-se o resto, também com um problema (e sem
    /// escrever por cima, que apagava o ato de vez).
    pub fn carregar(caminho: PathBuf) -> Self {
        let existe = std::fs::symlink_metadata(&caminho).is_ok();
        let lido: Option<Guardado> = crate::disco::ler_com_limite(&caminho, LIMITE_DA_LISTA)
            .and_then(|b| serde_json::from_slice(&b).ok());
        let mut problema = (existe && lido.is_none()).then(|| {
            format!("não consegui ler {}: a lista da família e as revogações não valem", caminho.display())
        });
        let g = lido.unwrap_or_default();
        let gravados = g.lista.as_ref().map_or(0, |t| t.atos.len());
        let lista = g.lista.and_then(|t| Lista::importar(t, Rigor::OQueValer).ok());
        // Um ato que não vale pode ser uma revogação: gravar por cima apagava-a.
        let validos = lista.as_ref().map_or(0, |l| l.registo().len());
        if problema.is_none() && validos < gravados {
            problema = Some(format!(
                "{} tem {} atos que não valem: segue-se o resto, sem escrever por cima",
                caminho.display(),
                gravados - validos
            ));
        }
        let estado = Estado { lista, renovada: g.renovada, maior_visto: g.maior_visto, visto_gravado: g.maior_visto };
        Self { caminho: Some(caminho), estado: Mutex::new(estado), problema }
    }

    /// Sem família e sem disco: o que usam os testes e quem ainda não entrou.
    pub fn nenhuma() -> Self {
        let estado = Estado { lista: None, renovada: 0, maior_visto: 0, visto_gravado: 0 };
        Self { caminho: None, estado: Mutex::new(estado), problema: None }
    }

    /// O `familia.json` existe mas não se leu: para mostrar a quem usa.
    pub fn problema(&self) -> Option<&str> {
        self.problema.as_deref()
    }

    /// Grava `novo` e só depois o põe em memória: se a gravação falhar, fica
    /// tudo como estava.
    fn trocar(&self, estado: &mut Estado, novo: Estado) -> Result<()> {
        if let Some(problema) = &self.problema {
            bail!("{problema}; não se escreve por cima");
        }
        if let Some(caminho) = &self.caminho {
            let bytes = serde_json::to_vec_pretty(&novo.guardado())?;
            // Gravar o que depois não se lê perdia a lista no arranque seguinte.
            if bytes.len() as u64 > LIMITE_DA_LISTA {
                bail!("a lista da família ficaria grande demais para ler");
            }
            crate::disco::gravar_inteiro(caminho, &bytes)
                .with_context(|| format!("não consegui gravar {}", caminho.display()))?;
        }
        *estado = Estado { visto_gravado: novo.maior_visto, ..novo };
        Ok(())
    }

    /// O que a lista diz de `quem`, agora.
    pub fn pertenca(&self, quem: &PublicIdentity) -> Pertenca {
        self.pertenca_em(quem, relogio())
    }

    fn pertenca_em(&self, quem: &PublicIdentity, sistema: u64) -> Pertenca {
        let mut estado = self.estado.lock().unwrap();
        let agora = estado.agora(sistema);
        if agora >= estado.visto_gravado.saturating_add(GRAVAR_VISTO) && estado.lista.is_some() {
            // Só protege contra um relógio atrasado depois de reabrir; se a
            // gravação falhar, a memória já tem o valor e segue-se.
            let novo = Estado { lista: estado.lista.clone(), ..*estado };
            let _ = self.trocar(&mut estado, novo);
        }
        let Some(lista) = &estado.lista else { return Pertenca::Fora };
        match lista.pertenca(&quem.fingerprint()) {
            Pertenca::Membro { .. } if !estado.em_dia(agora) => Pertenca::Fora,
            p => p,
        }
    }

    /// Entra na família desta `lista`: fixa a raiz e a contagem começa agora.
    /// Só sem família ainda, e com pelo menos um administrador nomeado pela raiz
    /// (uma lista vazia fabrica-a qualquer um que conheça a chave pública da
    /// raiz). Já numa família, usa-se [`Familia::juntar`], que não renova.
    pub fn seguir(&self, lista: Lista) -> Result<()> {
        self.seguir_em(lista, relogio())
    }

    fn seguir_em(&self, lista: Lista, sistema: u64) -> Result<()> {
        let mut estado = self.estado.lock().unwrap();
        if estado.lista.is_some() {
            bail!("este aparelho já está numa família");
        }
        if lista.administradores().is_empty() {
            bail!("a lista não tem nenhum administrador nomeado pela raiz");
        }
        let agora = estado.agora(sistema);
        let novo = Estado { lista: Some(lista), renovada: agora, ..*estado };
        self.trocar(&mut estado, novo)
    }

    /// Junta `lista` à que se segue, sem renovar: o que chega de um aparelho
    /// cuja lista não se sabe se está em dia. Devolve quantos atos eram novos.
    pub fn juntar(&self, lista: &Lista) -> Result<usize> {
        let mut estado = self.estado.lock().unwrap();
        let Some(atual) = &estado.lista else { bail!("este aparelho não está em nenhuma família") };
        let mut junta = atual.clone();
        let novos = junta.juntar(lista)?;
        if novos > 0 {
            let novo = Estado { lista: Some(junta), ..*estado };
            self.trocar(&mut estado, novo)?;
        }
        Ok(novos)
    }

    /// A contagem recomeça por contacto com `par`, que quem chama autenticou
    /// (a identidade com que a ligação foi feita). Só vale se `par` for agora
    /// membro desta lista: não revogado e com a lista ainda em dia. Uma lista
    /// expirada não se ressuscita assim; só voltando a entrar.
    pub fn renovar(&self, par: &PublicIdentity) -> Result<()> {
        self.renovar_em(par, relogio())
    }

    fn renovar_em(&self, par: &PublicIdentity, sistema: u64) -> Result<()> {
        if !matches!(self.pertenca_em(par, sistema), Pertenca::Membro { .. }) {
            bail!("só um membro com a lista em dia renova a lista");
        }
        let mut estado = self.estado.lock().unwrap();
        let agora = estado.agora(sistema);
        let novo = Estado { lista: estado.lista.clone(), renovada: agora, ..*estado };
        self.trocar(&mut estado, novo)
    }

    /// A lista que se segue.
    pub fn lista(&self) -> Option<Lista> {
        self.estado.lock().unwrap().lista.clone()
    }

    /// Quanto falta para a lista expirar: `None` sem família ou se nunca
    /// expira; zero se já expirou.
    pub fn resta(&self) -> Option<Duration> {
        let mut estado = self.estado.lock().unwrap();
        let agora = estado.agora(relogio());
        let dias = estado.lista.as_ref()?.dias_de_validade()?;
        let fim = estado.renovada.saturating_add(u64::from(dias) * DIA);
        Some(Duration::from_secs(fim.saturating_sub(agora)))
    }
}

/// Uma família acabada de fundar, ainda só em memória: a raiz, a chave de
/// administração deste aparelho e a lista em que a raiz a nomeia e ela inscreve
/// este aparelho. Nada se grava até [`Familia::criar`]; se se desistir antes, a
/// raiz perde-se e não fica família nenhuma.
pub struct Fundacao {
    raiz: ChaveDeFamilia,
    admin: ChaveDeFamilia,
    lista: Lista,
}

impl Fundacao {
    /// Funda uma família com `eu` como primeiro aparelho e administrador.
    pub fn nova(eu: &PublicIdentity) -> Result<Self> {
        let raiz = ChaveDeFamilia::gerar();
        let admin = ChaveDeFamilia::gerar();
        let nome = crate::mostravel(&eu.label);
        let mut lista = Lista::nova(raiz.publica());
        let agora = relogio();
        lista.assinar(&raiz, Acao::Nomear { admin: admin.publica(), nome: nome.clone() }, agora)?;
        lista.assinar(&admin, Acao::Inscrever { impressao: eu.fingerprint(), nome }, agora)?;
        Ok(Self { raiz, admin, lista })
    }

    /// A raiz, para a passar a papel ou a ficheiro antes de [`Familia::criar`].
    pub fn raiz(&self) -> &ChaveDeFamilia {
        &self.raiz
    }
}

const FORMATO_ADMIN: &str = "pombo-administracao-v1";

/// A chave de administração em disco, com a raiz da família a que pertence.
#[derive(Serialize, Deserialize)]
struct Administracao {
    formato: String,
    raiz: String,
    chave: String,
}

/// Lê a chave de administração de `caminho`, se for desta `raiz`.
pub fn carregar_administracao(caminho: &Path, raiz: &Chave) -> Option<ChaveDeFamilia> {
    let a: Administracao = serde_json::from_slice(&crate::disco::ler(caminho)?).ok()?;
    if a.formato != FORMATO_ADMIN || a.raiz != hex::encode(raiz) {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(&a.chave).ok()?.try_into().ok()?;
    Some(ChaveDeFamilia::de_bytes(bytes))
}

/// Grava a raiz cifrada com `palavra_passe` num ficheiro novo: nunca por cima de
/// outro, que podia ser a única cópia de uma chave.
pub fn gravar_raiz_cifrada(caminho: &Path, chave: &ChaveDeFamilia, palavra_passe: &str) -> Result<()> {
    crate::disco::gravar_novo(caminho, &raiz::cifrar(chave, palavra_passe)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{} já existe; escolhe outro nome", caminho.display())
        } else {
            anyhow::Error::new(e).context(format!("não consegui gravar {}", caminho.display()))
        }
    })
}

impl Familia {
    /// Grava a família fundada: primeiro a chave de administração em
    /// `caminho_admin`, depois a lista. Só sem família ainda. A raiz não se grava
    /// e apaga-se da memória ao sair daqui. Se o programa morrer entre as duas
    /// gravações, fica uma chave de administração sem família, inofensiva, que
    /// a próxima criação substitui.
    pub fn criar(&self, fundacao: Fundacao, caminho_admin: &Path) -> Result<()> {
        if let Some(problema) = &self.problema {
            bail!("{problema}; não se escreve por cima");
        }
        if self.estado.lock().unwrap().lista.is_some() {
            bail!("este aparelho já está numa família");
        }
        let Fundacao { raiz, admin, lista } = fundacao;
        drop(raiz);
        let guardada = Administracao {
            formato: FORMATO_ADMIN.into(),
            raiz: hex::encode(lista.raiz()),
            chave: hex::encode(admin.bytes()),
        };
        crate::disco::gravar_inteiro(caminho_admin, &serde_json::to_vec_pretty(&guardada)?)
            .with_context(|| format!("não consegui gravar {}", caminho_admin.display()))?;
        self.seguir(lista)
    }

    /// Se `chave` é a raiz da família que este aparelho segue.
    pub fn e_a_raiz(&self, chave: &Chave) -> bool {
        self.estado.lock().unwrap().lista.as_ref().is_some_and(|l| &l.raiz() == chave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{
        familia::{Acao, ChaveDeFamilia},
        identity::Identity,
    };

    struct Montagem {
        admin: ChaveDeFamilia,
        lista: Lista,
        tablet: PublicIdentity,
    }

    /// Uma família com um administrador e o tablet inscrito.
    fn montagem() -> Montagem {
        let raiz = ChaveDeFamilia::gerar();
        let admin = ChaveDeFamilia::gerar();
        let tablet = Identity::generate("Tablet").public();
        let mut lista = Lista::nova(raiz.publica());
        lista.assinar(&raiz, Acao::Nomear { admin: admin.publica(), nome: "A".into() }, 0).unwrap();
        lista
            .assinar(&admin, Acao::Inscrever { impressao: tablet.fingerprint(), nome: "Tablet".into() }, 0)
            .unwrap();
        Montagem { admin, lista, tablet }
    }

    const T0: u64 = 1_800_000_000;

    #[test]
    fn criar_grava_a_administracao_e_a_lista_e_so_uma_vez() {
        let d = std::env::temp_dir().join(format!("pombo-criar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let eu = Identity::generate("Portátil").public();
        let f = Familia::carregar(d.join("familia.json"));
        let fundacao = Fundacao::nova(&eu).unwrap();
        let raiz = fundacao.raiz().publica();
        let segredo = hex::encode(fundacao.raiz().bytes());
        f.criar(fundacao, &d.join("administracao")).unwrap();

        // A lista sobrevive a reabrir; este aparelho é membro; a raiz confere.
        let reaberta = Familia::carregar(d.join("familia.json"));
        assert!(matches!(reaberta.pertenca(&eu), Pertenca::Membro { .. }));
        assert!(reaberta.e_a_raiz(&raiz));
        assert!(!reaberta.e_a_raiz(&ChaveDeFamilia::gerar().publica()));
        // A chave de administração é a nomeada pela raiz, e só abre para ela.
        let admin = carregar_administracao(&d.join("administracao"), &raiz).unwrap();
        assert!(reaberta.lista().unwrap().administradores().contains_key(&admin.publica()));
        assert!(carregar_administracao(&d.join("administracao"), &[0; 32]).is_none());
        // A raiz não ficou em claro em lado nenhum.
        for ficheiro in std::fs::read_dir(&d).unwrap() {
            let bytes = std::fs::read(ficheiro.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&segredo));
        }
        // Criar outra vez, já com família, não mexe na administração.
        let antes = std::fs::read(d.join("administracao")).unwrap();
        assert!(reaberta.criar(Fundacao::nova(&eu).unwrap(), &d.join("administracao")).is_err());
        assert_eq!(std::fs::read(d.join("administracao")).unwrap(), antes);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn um_ato_estragado_no_ficheiro_avisa_e_nao_se_escreve_por_cima() {
        let d = std::env::temp_dir().join(format!("pombo-estragado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut m = montagem();
        m.lista
            .assinar(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, 0)
            .unwrap();
        let f = Familia::carregar(d.join("familia.json"));
        f.seguir_em(m.lista, T0).unwrap();
        // Estraga a assinatura de um ato no disco.
        let caminho = d.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        let assinatura = g["lista"]["atos"][0]["assinatura"].as_str().unwrap().to_string();
        let trocada = format!("{}{}", if assinatura.starts_with('0') { '1' } else { '0' }, &assinatura[1..]);
        g["lista"]["atos"][0]["assinatura"] = trocada.into();
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();
        let antes = std::fs::read(&caminho).unwrap();

        let reaberta = Familia::carregar(caminho.clone());
        assert!(reaberta.problema().is_some_and(|p| p.contains("não valem")));
        // Gravar (o instante visto, uma renovação) não apaga o ato do disco.
        let _ = reaberta.pertenca_em(&m.tablet, T0 + 10 * DIA);
        assert!(reaberta.renovar_em(&m.tablet, T0 + 10 * DIA).is_err());
        assert_eq!(std::fs::read(&caminho).unwrap(), antes);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn expira_por_duracao_e_o_relogio_para_tras_nao_estica() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        let membro = |t| matches!(f.pertenca_em(&m.tablet, t), Pertenca::Membro { .. });

        // Renovar por um membro, ainda em dia, recomeça a contagem.
        f.renovar_em(&m.tablet, T0 + 89 * DIA).unwrap();
        assert!(membro(T0 + 179 * DIA));
        assert!(!membro(T0 + 179 * DIA + 1));
        // Já se viu um instante depois do fim: atrasar o relógio não ressuscita,
        // e o contacto com um membro também não (já não o é).
        assert!(!membro(T0));
        assert!(f.renovar_em(&m.tablet, T0).is_err());
        assert!(!membro(T0));
    }

    #[test]
    fn so_um_membro_renova_e_entrar_so_uma_vez() {
        let m = montagem();
        let f = Familia::nenhuma();
        // Uma lista vazia da mesma raiz fabrica-a qualquer um: não serve para entrar.
        assert!(f.seguir_em(Lista::nova(m.lista.raiz()), T0).is_err());
        f.seguir_em(m.lista.clone(), T0).unwrap();
        // Já dentro, entrar outra vez (mesmo com a mesma lista) não renova.
        assert!(f.seguir_em(m.lista.clone(), T0 + 80 * DIA).is_err());
        // Um estranho não renova.
        let estranho = Identity::generate("Estranho").public();
        assert!(f.renovar_em(&estranho, T0 + 80 * DIA).is_err());
        assert!(!matches!(f.pertenca_em(&m.tablet, T0 + 91 * DIA), Pertenca::Membro { .. }));
    }

    #[test]
    fn valores_extremos_no_ficheiro_nao_rebentam() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        {
            let mut e = f.estado.lock().unwrap();
            e.visto_gravado = u64::MAX;
            e.renovada = u64::MAX;
        }
        drop(f.pertenca_em(&m.tablet, u64::MAX));
        let _ = f.resta();
    }

    #[test]
    fn expirada_os_revogados_continuam_revogados() {
        let mut m = montagem();
        m.lista
            .assinar(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, 0)
            .unwrap();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        assert_eq!(f.pertenca_em(&m.tablet, T0 + 1000 * DIA), Pertenca::Revogado);
    }

    #[test]
    fn nunca_nao_expira_e_sem_familia_ninguem_e_membro() {
        let mut m = montagem();
        m.lista.assinar(&m.admin, Acao::Validade { dias: None }, 0).unwrap();
        let f = Familia::nenhuma();
        assert_eq!(f.pertenca_em(&m.tablet, T0), Pertenca::Fora);
        f.seguir_em(m.lista, T0).unwrap();
        assert!(matches!(f.pertenca_em(&m.tablet, T0 + 5000 * DIA), Pertenca::Membro { .. }));
    }

    #[test]
    fn outra_familia_recusa_se_e_juntar_nao_renova() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista.clone(), T0).unwrap();
        assert!(f.seguir_em(montagem().lista, T0).is_err());
        assert!(f.juntar(&montagem().lista).is_err(), "juntou uma lista de outra família");

        let mut mais = m.lista.clone();
        mais.assinar(&m.admin, Acao::Inscrever { impressao: [5; 32], nome: "x".into() }, 0).unwrap();
        assert_eq!(f.juntar(&mais).unwrap(), 1);
        assert_eq!(f.juntar(&mais).unwrap(), 0);
        // A contagem continua a ser a de T0.
        assert!(!matches!(f.pertenca_em(&m.tablet, T0 + 91 * DIA), Pertenca::Membro { .. }));
    }

    #[test]
    fn uma_lista_grande_le_se_e_um_ficheiro_ilegivel_nao_se_apaga() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-grande-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("familia.json");
        // Mais de 1 MiB, o limite dos outros registos.
        let mut m = montagem();
        for i in 0..2500u32 {
            let mut impressao = [0u8; 32];
            impressao[..4].copy_from_slice(&i.to_be_bytes());
            let nome = format!("{i:>120}");
            m.lista.assinar(&m.admin, Acao::Revogar { impressao, nome }, 0).unwrap();
        }
        Familia::carregar(caminho.clone()).seguir_em(m.lista, T0).unwrap();
        assert!(std::fs::metadata(&caminho).unwrap().len() > 1 << 20);
        let f = Familia::carregar(caminho.clone());
        assert!(f.problema().is_none());
        assert_eq!(f.lista().unwrap().revogados().len(), 2500);

        // Ilegível: sem família, com o problema à vista, e nada por cima.
        std::fs::write(&caminho, b"lixo").unwrap();
        let f = Familia::carregar(caminho.clone());
        assert!(f.problema().is_some());
        assert!(f.seguir_em(montagem().lista, T0).is_err());
        assert_eq!(std::fs::read(&caminho).unwrap(), b"lixo");
        // Em falta não é problema: é só não estar numa família.
        assert!(Familia::carregar(dir.join("nenhum.json")).problema().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sobrevive_a_reabrir_com_a_contagem_e_o_maior_instante() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("familia.json");
        let m = montagem();
        let f = Familia::carregar(caminho.clone());
        f.seguir_em(m.lista, T0).unwrap();
        // Visto um instante muito à frente (grava-se, passada a margem).
        assert_eq!(f.pertenca_em(&m.tablet, T0 + 100 * DIA), Pertenca::Fora);
        drop(f);

        let f = Familia::carregar(caminho.clone());
        // O relógio voltou atrás com o aparelho desligado: continua expirada.
        assert_eq!(f.pertenca_em(&m.tablet, T0 + DIA), Pertenca::Fora);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
