//! Descoberta na rede local, por mDNS.
//!
//! Acaba com os endereços escritos à mão. Cada dispositivo à espera anuncia-se,
//! e quem envia procura pelo nome — `pombo enviar foto.jpg "Portátil"` em vez
//! de decorar `192.168.1.50:53318`.
//!
//! Só cobre a rede local, por desenho: o mDNS é multicast e não atravessa
//! routers. Pelo Tailscale ou pela internet o endereço continua a escrever-se,
//! até o relay de S7 trazer um registo próprio.

use std::{collections::HashMap, net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use pombo_correio_core::identity::PublicIdentity;

/// Tipo de serviço. O sufixo `._tcp.local.` é o que o mDNS exige.
const SERVICE: &str = "_pombo._tcp.local.";

/// Chave TXT com a impressão digital, para distinguir dois dispositivos com o
/// mesmo nome — dois telemóveis "Android" na mesma casa não são improváveis.
const FP_KEY: &str = "fp";

/// Um dispositivo encontrado na rede.
pub struct Discovered {
    pub name: String,
    pub address: SocketAddr,
    /// Impressão digital anunciada. **Não é de confiar**: qualquer um pode
    /// anunciar o que quiser. Serve para distinguir e para mostrar, nunca para
    /// autenticar — quem autentica é o envelope, que só o dono da chave abre.
    pub fingerprint: Option<String>,
}

/// Mantém o anúncio vivo enquanto existir.
pub struct Announcement {
    daemon: ServiceDaemon,
    full_name: String,
}

impl Drop for Announcement {
    fn drop(&mut self) {
        // Sem isto o dispositivo continuaria a aparecer na lista dos outros
        // durante minutos depois de desligado, e quem enviasse falhava sem
        // perceber porquê.
        let _ = self.daemon.unregister(&self.full_name);
        let _ = self.daemon.shutdown();
    }
}

/// Impressão digital curta, tal como vai no anúncio.
///
/// Um só sítio a decidir a forma, para que o anúncio e o filtro do próprio
/// dispositivo comparem exatamente a mesma coisa.
pub fn short_fingerprint(me: &PublicIdentity) -> String {
    hex::encode(me.fingerprint())[..16].to_string()
}

/// Anuncia este dispositivo na rede local.
pub fn announce(me: &PublicIdentity, port: u16) -> Result<Announcement> {
    let daemon = ServiceDaemon::new().context("não consegui arrancar o mDNS")?;

    // O nome de anfitrião tem de ser único na rede; o nome legível não serve,
    // porque pode repetir-se. A impressão digital resolve, e como só entram
    // dígitos hexadecimais não há caracteres a escapar.
    let fp = short_fingerprint(me);
    let host = format!("pombo-{fp}.local.");

    let properties: HashMap<String, String> =
        HashMap::from([(FP_KEY.to_string(), fp)]);

    // Endereço vazio: a biblioteca deteta sozinha os das interfaces ativas.
    // Fixar um IP aqui partiria em qualquer máquina com Wi-Fi e cabo, ou com o
    // Tailscale a somar mais uma interface.
    // Uma identidade de antes do limite pode ter um nome comprido.
    let info = ServiceInfo::new(SERVICE, &crate::device_name::limit_to(&me.label), &host, "", port, properties)
        .context("dados de anúncio inválidos")?
        .enable_addr_auto();

    let full_name = info.get_fullname().to_string();
    daemon.register(info).context("não consegui anunciar")?;

    Ok(Announcement { daemon, full_name })
}

/// Preferência de um endereço: menor é melhor.
///
/// A ordem importa muito mais do que parece. Um dispositivo na mesma casa
/// anuncia o IP da LAN (`192.168.x`, `10.x`) **e** o do Tailscale (`100.x`). Se
/// se escolher o do Tailscale estando ambos na LAN, o tráfego sai de casa e
/// volta pelo relay do Tailscale — uns míseros ~2 MB/s — em vez dos ~100 MB/s
/// da rede local. Por isso a gama do Tailscale (CGNAT, 100.64.0.0/10) fica
/// **abaixo** de qualquer outro IPv4. O IPv6 fica por último: numa rede
/// doméstica depende do que o router e a firewall deixam passar.
fn preference(ip: &std::net::IpAddr) -> u8 {
    match ip {
        std::net::IpAddr::V4(a) => {
            let o = a.octets();
            // 100.64.0.0/10 — a gama que o Tailscale usa.
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                1
            } else {
                0
            }
        }
        std::net::IpAddr::V6(_) => 2,
    }
}

/// Escolhe com que endereço falar, de entre os que um dispositivo anuncia.
///
/// A biblioteca entrega-os num conjunto sem ordem; sem uma ordenação estável,
/// pegar no primeiro daria endereços diferentes a cada execução, sentido como
/// falhas ao calhas. Ordena-se pela preferência acima e, dentro dela, pelo
/// texto, só para o resultado ser reproduzível.
///
/// O `loopback` é descartado: um dispositivo que anuncie `127.0.0.1` está a
/// falar de si próprio, e enviar para lá nunca sairia da máquina de origem.
fn choose_ip(addresses: impl Iterator<Item = std::net::IpAddr>) -> Option<std::net::IpAddr> {
    let mut ips: Vec<_> = addresses.filter(|i| !i.is_loopback()).collect();
    ips.sort_by_key(|i| (preference(i), i.to_string()));
    ips.into_iter().next()
}

/// Procura dispositivos durante `prazo`, sem contar o próprio.
///
/// É preciso um prazo porque o mDNS não tem fim: as respostas vão chegando e
/// nada indica que chegaram todas. Espera-se um bocado e mostra-se o que houver.
///
/// `ignorar` é a impressão digital deste dispositivo: como cada aparelho também
/// se vê a si próprio na rede, filtra-se pela impressão — nunca pelo IP, que é
/// múltiplo (Wi-Fi, cabo, Tailscale) e muda, nem pelo nome, que se pode repetir
/// entre aparelhos distintos. A impressão deriva das chaves e é única.
pub fn search(deadline: Duration, ignore: Option<&str>) -> Result<Vec<Discovered>> {
    let daemon = ServiceDaemon::new().context("não consegui arrancar o mDNS")?;
    let receiver = daemon.browse(SERVICE).context("não consegui procurar")?;

    let end = std::time::Instant::now() + deadline;
    let mut found: HashMap<String, Discovered> = HashMap::new();

    while let Some(remaining) = end.checked_duration_since(std::time::Instant::now()) {
        let Ok(event) = receiver.recv_timeout(remaining) else {
            break;
        };

        if let ServiceEvent::ServiceResolved(service) = event {
            let fingerprint = service
                .txt_properties
                .get_property_val_str(FP_KEY)
                .map(str::to_string);

            // Sou eu próprio — não me mostro a mim mesmo. O `is_some` evita que
            // um `ignorar` a `None` coincida com um anúncio sem impressão e o
            // esconda por engano.
            if ignore.is_some() && fingerprint.as_deref() == ignore {
                continue;
            }

            let Some(ip) = choose_ip(service.addresses.iter().map(|s| s.to_ip_addr())) else {
                continue;
            };

            let name = service
                .fullname
                .strip_suffix(&format!(".{SERVICE}"))
                .unwrap_or(&service.fullname)
                .to_string();

            found.insert(
                service.fullname.clone(),
                Discovered { name, address: SocketAddr::new(ip, service.port), fingerprint },
            );
        }
    }

    let _ = daemon.shutdown();

    let mut list: Vec<_> = found.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

/// O endereço, se o que se escreveu já o for (com ou sem porta): então não há
/// busca na rede.
pub fn literal(destination: &str, default_port: u16) -> Option<SocketAddr> {
    destination
        .parse::<SocketAddr>()
        .ok()
        .or_else(|| destination.parse::<std::net::IpAddr>().ok().map(|ip| SocketAddr::new(ip, default_port)))
}

/// Traduz o que o utilizador escreveu num endereço.
///
/// Um endereço literal usa-se tal e qual — é o que serve o Tailscale e tudo o
/// que esteja fora da rede local. Só se recorre ao mDNS quando o que veio não
/// se parece com um endereço, o que evita esperar pela rede à toa.
///
/// Não escreve no terminal (esta camada nunca escreve): quem quiser dizer «à
/// procura de…» pergunta antes a [`literal`].
pub fn resolver(destination: &str, default_port: u16, ignore: Option<&str>) -> Result<SocketAddr> {
    Ok(find(destination, default_port, ignore)?.0)
}

/// Como [`resolver`], e também a impressão curta anunciada (nenhuma para um
/// endereço escrito à mão), para conferir com a identidade que lá responder.
pub fn find(
    destination: &str,
    default_port: u16,
    ignore: Option<&str>,
) -> Result<(SocketAddr, Option<String>)> {
    if let Some(a) = literal(destination, default_port) {
        return Ok((a, None));
    }
    let found = search(Duration::from_secs(3), ignore)?;

    let equal: Vec<_> = found
        .iter()
        .filter(|d| d.name.eq_ignore_ascii_case(destination))
        .collect();

    match equal.as_slice() {
        [one] => Ok((one.address, one.fingerprint.clone())),
        [] if found.is_empty() => {
            anyhow::bail!(
                "não encontrei \"{destination}\" nem nenhum outro dispositivo.\n\
                 Confirma que o outro lado tem `pombo receber` a correr e que estão na mesma rede.\n\
                 Fora da rede local (Tailscale, internet) escreve o endereço."
            )
        }
        [] => {
            let names: Vec<_> = found.iter().map(|d| crate::displayable(&d.name)).collect();
            anyhow::bail!(
                "não encontrei \"{destination}\". Estão à espera: {}",
                names.join(", ")
            )
        }
        several => {
            // Não se escolhe por adivinhação: enviar um ficheiro ao dispositivo
            // errado é pior do que falhar com uma pergunta.
            let detail: Vec<_> = several
                .iter()
                .map(|d| format!("{} ({})", d.address, crate::readable(d.fingerprint.as_deref().unwrap_or("?"))))
                .collect();
            anyhow::bail!(
                "há {} dispositivos chamados \"{destination}\": {}.\n\
                 Escreve o endereço de qual queres.",
                several.len(),
                detail.join(", ")
            )
        }
    }
}

/// Diz se em `endereco` está mesmo o dispositivo esperado.
///
/// Devolve `false` a qualquer falha. Não vale a pena distinguir "não respondeu"
/// de "respondeu outra coisa": em ambos os casos o caminho certo é o mesmo —
/// deitar a dica fora e procurar.
///
/// O tempo de ligação é curto de propósito. Um IP que já não tem ninguém não
/// recusa a ligação, fica calado, e o sistema só desiste ao fim de minutos —
/// esperar isso seria muito pior do que a busca que se está a evitar.
async fn who_is_at(address: SocketAddr, fingerprint: Option<&str>) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return false;
    };
    let Ok(reply) = client
        .get(format!("http://{address}/identidade"))
        .send()
        .await
    else {
        return false;
    };
    let Ok(theirs) = reply.json::<PublicIdentity>().await else {
        return false;
    };
    match fingerprint {
        Some(expected) => short_fingerprint(&theirs) == expected,
        // Sem impressão para comparar, ter respondido é quanto se pode exigir.
        None => true,
    }
}

/// Resolve um destino aproveitando o endereço que a lista já conhece.
///
/// A lista de dispositivos vem da descoberta e já traz o endereço de cada um;
/// mandar o [`resolver`] procurá-lo outra vez custava os 3 segundos inteiros da
/// janela de mDNS **antes** de o envio sequer começar — no Android, antes de o
/// seletor de ficheiros abrir, que é onde mais se notava.
///
/// Aqui esse endereço entra como dica e confirma-se com um pedido curto. Só se
/// a dica não servir — a máquina mudou de IP, ou o IP passou entretanto para
/// outro dispositivo — é que se paga a busca.
///
/// A impressão comparada aqui **não autentica** ninguém (ver [`Descoberto`]):
/// serve para não entregar o ficheiro ao dispositivo errado por o endereço
/// estar velho. Quem autentica continua a ser o envelope, que só o dono da
/// chave abre.
pub async fn resolve_with_hint(
    hint: Option<SocketAddr>,
    destination: &str,
    fingerprint: Option<&str>,
    default_port: u16,
    ignore: Option<&str>,
) -> Result<SocketAddr> {
    if let Some(d) = hint
        && who_is_at(d, fingerprint).await
    {
        return Ok(d);
    }

    // A busca é bloqueante (espera a janela toda), por isso sai da thread do
    // runtime.
    let destination = destination.to_string();
    let ignore = ignore.map(str::to_string);
    tokio::task::spawn_blocking(move || resolver(&destination, default_port, ignore.as_deref()))
        .await
        .context("a busca pelo destino não chegou ao fim")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn ips(l: &[&str]) -> Vec<IpAddr> {
        l.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[test]
    fn ipv4_beats_ipv6() {
        let chosen = choose_ip(ips(&["2a01:11:a31::1", "192.168.1.50"]).into_iter());
        assert_eq!(chosen, Some("192.168.1.50".parse().unwrap()));
    }

    #[test]
    fn ipv6_serves_when_it_is_the_only_one() {
        let chosen = choose_ip(ips(&["2a01:11:a31::1"]).into_iter());
        assert_eq!(chosen, Some("2a01:11:a31::1".parse().unwrap()));
    }

    #[test]
    fn loopback_is_discarded() {
        // Anunciar 127.0.0.1 é falar de si próprio; enviar para lá nunca sairia
        // da máquina de origem.
        let chosen = choose_ip(ips(&["127.0.0.1", "192.168.1.50"]).into_iter());
        assert_eq!(chosen, Some("192.168.1.50".parse().unwrap()));
        assert_eq!(choose_ip(ips(&["127.0.0.1", "::1"]).into_iter()), None);
    }

    #[test]
    fn the_choice_does_not_depend_on_input_order() {
        // O conjunto que a biblioteca entrega não tem ordem definida; sem esta
        // garantia o mesmo dispositivo dava endereços diferentes a cada corrida.
        let a = choose_ip(ips(&["192.168.1.50", "192.168.1.20", "10.0.0.5"]).into_iter());
        let b = choose_ip(ips(&["10.0.0.5", "192.168.1.50", "192.168.1.20"]).into_iter());
        assert_eq!(a, b);
    }

    #[test]
    fn lan_beats_tailscale() {
        // O bug do ~2 MB/s: com ambos na mesma casa, escolher o 100.x do
        // Tailscale mandava o tráfego pelo relay em vez da rede local. O IP da
        // LAN tem de ganhar, apesar de "100..." vir antes de "192..." no texto.
        for lan in ["192.168.1.50", "10.0.0.5", "172.16.3.4"] {
            let chosen = choose_ip(ips(&["100.100.20.30", lan]).into_iter());
            assert_eq!(chosen, Some(lan.parse().unwrap()), "não escolheu a LAN sobre o Tailscale");
        }
    }

    #[test]
    fn only_the_tailscale_range_is_deprioritized() {
        // 100.64.0.0/10, e nada à volta dela.
        for (ip, penalized) in [
            ("100.63.255.255", false),
            ("100.64.0.0", true),
            ("100.127.255.255", true),
            ("100.128.0.0", false),
            ("192.100.0.1", false),
        ] {
            assert_eq!(preference(&ip.parse().unwrap()) == 1, penalized, "{ip}");
        }
    }

    #[test]
    fn tailscale_serves_when_it_is_the_only_one() {
        // Fora de casa, o Tailscale é o único caminho — e aí tem de ser usado.
        let chosen = choose_ip(ips(&["100.100.20.30"]).into_iter());
        assert_eq!(chosen, Some("100.100.20.30".parse().unwrap()));
    }

    #[test]
    fn no_addresses_no_choice() {
        assert_eq!(choose_ip(std::iter::empty()), None);
    }

    #[test]
    fn short_fingerprint_is_stable_and_derives_from_the_identity() {
        use pombo_correio_core::identity::Identity;
        let id = Identity::generate("x");
        let a = short_fingerprint(&id.public());
        // Estável entre chamadas...
        assert_eq!(a, short_fingerprint(&id.public()));
        assert_eq!(a.len(), 16);
        // ...e diferente para outra identidade — é isto que garante que o filtro
        // do próprio dispositivo nunca esconde um aparelho diferente.
        assert_ne!(a, short_fingerprint(&Identity::generate("x").public()));
    }

    #[test]
    fn literal_address_skips_the_network() {
        // Escrever o endereço tem de continuar a funcionar: é o caminho do
        // Tailscale e de tudo o que esteja fora da rede local.
        assert_eq!(
            resolver("192.168.1.50:9999", 53318, None).unwrap(),
            "192.168.1.50:9999".parse().unwrap()
        );
        assert_eq!(
            resolver("192.168.1.50", 53318, None).unwrap(),
            "192.168.1.50:53318".parse().unwrap()
        );
        assert_eq!(
            resolver("100.64.0.1", 53318, None).unwrap(),
            "100.64.0.1:53318".parse().unwrap()
        );
    }
}
