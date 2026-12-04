// Os textos dos ecrãs de confiança, num só sítio.
//
// Os dos ecrãs mais antigos ainda estão no componente; os novos nascem aqui,
// para a tradução (no S16) ser acrescentar uma língua a este ficheiro.

export const textos = {
  confirmar: {
    titulo: (nome: string) => `Confirmar «${nome}»`,
    corpo:
      "Ainda nada foi enviado. Compara este número com o que aparece nas Definições do " +
      "outro aparelho, frente a frente ou ao telefone:",
    mudouTitulo: (nome: string) => `Atenção: «${nome}» mudou`,
    mudouCorpo:
      "Este nome já tinha sido confirmado com outro número. Ou a app foi reinstalada " +
      "nesse aparelho, ou outro aparelho está a fazer-se passar por ele. Não envies sem comparar.",
    nao: "Não enviar",
    sim: "São iguais — enviar",
  },
  pedido: {
    titulo: (nome: string, ficheiro: string, tamanho: string) =>
      `«${nome}» quer enviar-te «${ficheiro}» (${tamanho})`,
    corpo:
      "Aceitar este aparelho? Nada foi recebido. Compara este número com o que aparece no " +
      "outro aparelho, frente a frente ou ao telefone:",
    nao: "Agora não",
    sim: "Aceitar",
    aceite: "Aceite. Pede para enviarem de novo.",
  },
  aEspera: {
    titulo: (nome: string) => `À espera de que «${nome}» aceite este aparelho`,
    corpo:
      "Ainda nada foi enviado. Do outro lado aparece um pedido com este número, que deve ser igual:",
    nao: "Desistir",
    sim: "Já aceitou — tentar de novo",
  },
  familia: {
    aba: "Família",
    problema: "Atenção à família",
    semFamilia: {
      titulo: "Ainda não há família",
      corpo:
        "Numa família, os aparelhos de casa aceitam-se uns aos outros: compara-se o número uma vez, " +
        "ao inscrever cada aparelho, e não a cada par. Quem cria fica administrador, e recebe um " +
        "código para guardar em papel: é a raiz, que recupera a família se este aparelho se perder.",
      criar: "Criar família",
    },
    codigo: {
      titulo: "Escreve este código em papel",
      corpo:
        "É a raiz da família. Guarda o papel num sítio seguro: quem o tiver manda na família, e " +
        "sem ele não se recupera um aparelho de administração perdido. Não lhe tires fotografia.",
      escrito: "Já o escrevi",
    },
    confirmar: {
      titulo: "Confirma que ficou bem copiado",
      grupo: (n: number) => `Grupo ${n}`,
      botao: "Confirmar",
    },
    ficheiro: {
      titulo: "Também num ficheiro cifrado? (opcional)",
      corpo:
        "Um ficheiro com a raiz, protegido por uma palavra-passe. Serve de segunda cópia, numa pen " +
        "ou noutro aparelho. Se escolheres, a app pergunta onde o gravar.",
      quero: "Guardar também num ficheiro",
      sugerida: "Palavra-passe sugerida (podes usar outra):",
      palavraPasse: "Palavra-passe",
      repetir: "Outra vez",
      diferentes: "As duas não são iguais.",
      criar: "Criar família",
      aCriar: "A criar...",
    },
    desistir: "Desistir",
    validade: {
      titulo: "Validade da lista",
      resta: (d: number) => `Vale mais ${d} ${d === 1 ? "dia" : "dias"} neste aparelho.`,
      expirada:
        "Expirou neste aparelho: os membros já não são aceites (as revogações continuam). " +
        "Volta a valer quando chegar um ato novo de um administrador — basta um aparelho de " +
        "administração abrir a app e trocar a lista com este.",
      nuncaExpira: "Não expira.",
      nuncaAviso:
        "Sem validade, um aparelho que nunca receba uma revogação continua a aceitar o revogado: " +
        "a revogação passa a depender de os aparelhos trocarem listas.",
      opcao: (d: number | null) => (d === null ? "Nunca" : `${d} dias`),
    },
    administradores: "Administradores",
    reserva: "Na reserva (entra quando um dos três sair)",
    soARaizTira:
      "Um pedido sai ao fim de 48 h se o visado não o cancelar; o visado pode cancelá-lo em qualquer " +
      "altura. Contra a vontade dele, só a raiz retira.",
    esteAparelho: "este aparelho",
    pedidos: "Pedidos de retirada",
    pedido: (autor: string, nome: string) => `${autor} pediu para retirar ${nome}`,
    faltam: (h: number) => `vale daqui a ${h} h, se ninguém cancelar`,
    jaVale: "já vale neste aparelho",
    naoSeAplica: "já não se aplica (quem pediu ou o visado saiu entretanto)",
    cancelado: "cancelado",
    membros: "Membros",
    membrosCortados: (n: number, total: number) => `Mostram-se ${n} de ${total} membros.`,
    revogarPorNome: "Revogar outro, pelo nome ou pelo início da impressão:",
    revogadosCortados: (n: number) => `… e mais ${n}.`,
    desconhecida:
      "Nenhum membro reconhece este aparelho: pode ser um convite de uma cópia velha da lista. " +
      "Pede um convite novo a um administrador, ou sai desta família.",
    sair: "Sair da família",
    sairConfirma: "Sair? (o ficheiro fica guardado)",
    administra: (admin: string) => `administra «${admin}»`,
    revogadoAdministra: (nome: string, admin: string) =>
      `${nome} foi revogado mas guarda a chave de «${admin}»: retira-a em Administradores.`,
    revogados: "Revogados",
    registoTitulo: "Registo",
    registoCortado: (n: number, total: number) => `As ${n} mais recentes de ${total}.`,
    reparar: "Reparar (guarda uma cópia do ficheiro como está)",
    reparado: (copia: string) => `Reparado. O ficheiro como estava ficou em ${copia}.`,
    acoes: {
      pedirRetirada: "Pedir retirada",
      retirarJa: "Retirar já (com a raiz)",
      cancelar: "Cancelar",
      cancelarComRaiz: "Cancelar (com a raiz)",
      revogar: "Revogar",
      revogarConfirma: (nome: string) => `Revogar ${nome} para sempre?`,
      revogarNota:
        "Revogar um aparelho não retira um administrador: a chave de administração é outra, e tira-se com «Retirar».",
      revogarAdmin: (admin: string) =>
        `Este aparelho guarda a chave de «${admin}». Revogá-lo não a tira: retira também «${admin}» em Administradores.`,
      nomearEste: "Tornar este aparelho administrador (com a raiz)",
    },
    convite: {
      titulo: (nome: string) => `${nome} convidou este aparelho para a família`,
      de: (administrador: string, familia: string, lista: string) =>
        `Família ${familia}, convite do administrador «${administrador}», lista de ${lista}.`,
      corpo: "Compara este número com o que esse aparelho mostra. Só aceita se for igual.",
      aceitar: "É igual — entrar",
      recusar: "Recusar",
    },
    inscrever: {
      titulo: "Inscrever um aparelho",
      corpo:
        "Escolhe o aparelho. Ele tem de ter a app aberta, e recebe um convite para aceitar do lado dele.",
      nenhum: "Nenhum aparelho à vista na rede local.",
      comparar: (nome: string) => `Compara este número com o que ${nome} mostra nas Definições:`,
      igual: "É igual — inscrever",
      convidado: (nome: string) => `${nome} ficou inscrito. Falta aceitar o convite nesse aparelho.`,
    },
    outros:
      "As mudanças valem já neste aparelho. Os outros sabem delas quando receberem a lista.",
    raiz: {
      titulo: "A raiz da família",
      papel: "Código em papel",
      ficheiro: "Ficheiro cifrado",
      codigo: "Os 14 grupos (espaços e hífenes à vontade)",
      escolher: "Escolher o ficheiro",
      escolhido: "Ficheiro escolhido: é desta família.",
      palavraPasse: "Palavra-passe do ficheiro",
      continuar: "Continuar",
      aAbrir: "A abrir (demora um pouco, de propósito)...",
    },
    registo: {
      raiz: "a raiz",
      nomear: (q: string, a: string) => `${q} nomeou ${a} administrador`,
      inscrever: (q: string, a: string) => `${q} inscreveu ${a}`,
      revogar: (q: string, a: string) => `${q} revogou ${a}`,
      validade: (q: string, d: string) => `${q} mudou a validade para ${d} dias`,
      nuncaExpira: (q: string) => `${q} pôs a lista a não expirar`,
      retirar: (q: string, a: string) => `${q} retirou ${a} de administrador`,
      pedirRetirada: (q: string, a: string) => `${q} pediu para retirar ${a}`,
      cancelarRetirada: (q: string, a: string) => `${q} cancelou o pedido contra ${a}`,
      desconhecida: (q: string) => `${q} assinou um ato que esta versão não conhece`,
    },
  },
};
