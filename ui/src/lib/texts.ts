// The texts of the trust screens, in one place.
//
// Those of the older screens are still in the component; new ones are born
// here, so translating (in S16) means adding a language to this file.

export const texts = {
  confirm: {
    title: (name: string) => `Confirmar «${name}»`,
    body:
      "Ainda nada foi enviado. Compara este número com o que aparece nas Definições do " +
      "outro aparelho, frente a frente ou ao telefone:",
    changedTitle: (name: string) => `Atenção: «${name}» mudou`,
    changedBody:
      "Este nome já tinha sido confirmado com outro número. Ou a app foi reinstalada " +
      "nesse aparelho, ou outro aparelho está a fazer-se passar por ele. Não envies sem comparar.",
    no: "Não enviar",
    yes: "São iguais — enviar",
  },
  request: {
    title: (name: string, file: string, size: string) =>
      `«${name}» quer enviar-te «${file}» (${size})`,
    body:
      "Aceitar este aparelho? Nada foi recebido. Compara este número com o que aparece no " +
      "outro aparelho, frente a frente ou ao telefone:",
    no: "Agora não",
    yes: "Aceitar",
    accepted: "Aceite. Pede para enviarem de novo.",
  },
  waiting: {
    title: (name: string) => `À espera de que «${name}» aceite este aparelho`,
    body:
      "Ainda nada foi enviado. Do outro lado aparece um pedido com este número, que deve ser igual:",
    no: "Desistir",
    yes: "Já aceitou — tentar de novo",
  },
  family: {
    tab: "Família",
    problem: "Atenção à família",
    noFamily: {
      title: "Ainda não há família",
      body:
        "Numa família, os aparelhos de casa aceitam-se uns aos outros: compara-se o número uma vez, " +
        "ao inscrever cada aparelho, e não a cada par. Quem cria fica administrador, e recebe um " +
        "código para guardar em papel: é a raiz, que recupera a família se este aparelho se perder.",
      create: "Criar família",
    },
    code: {
      title: "Escreve este código em papel",
      body:
        "É a raiz da família. Guarda o papel num sítio seguro: quem o tiver manda na família, e " +
        "sem ele não se recupera um aparelho de administração perdido. Não lhe tires fotografia.",
      written: "Já o escrevi",
    },
    confirm: {
      title: "Confirma que ficou bem copiado",
      group: (n: number) => `Grupo ${n}`,
      button: "Confirmar",
    },
    file: {
      title: "Também num ficheiro cifrado? (opcional)",
      body:
        "Um ficheiro com a raiz, protegido por uma palavra-passe. Serve de segunda cópia, numa pen " +
        "ou noutro aparelho. Se escolheres, a app pergunta onde o gravar.",
      want: "Guardar também num ficheiro",
      suggested: "Palavra-passe sugerida (podes usar outra):",
      password: "Palavra-passe",
      repeat: "Outra vez",
      different: "As duas não são iguais.",
      create: "Criar família",
      creating: "A criar...",
    },
    giveUp: "Desistir",
    validity: {
      title: "Validade da lista",
      remaining: (d: number) => `Vale mais ${d} ${d === 1 ? "dia" : "dias"} neste aparelho.`,
      expired:
        "Expirou neste aparelho: os membros já não são aceites (as revogações continuam). " +
        "Volta a valer quando chegar um ato novo de um administrador — basta um aparelho de " +
        "administração abrir a app e trocar a lista com este.",
      neverExpires: "Não expira.",
      neverWarning:
        "Sem validade, um aparelho que nunca receba uma revogação continua a aceitar o revogado: " +
        "a revogação passa a depender de os aparelhos trocarem listas.",
      option: (d: number | null) => (d === null ? "Nunca" : `${d} dias`),
    },
    admins: "Administradores",
    standby: "Na reserva (entra quando um dos três sair)",
    onlyRootRemoves:
      "Um pedido sai ao fim de 48 h se o visado não o cancelar; o visado pode cancelá-lo em qualquer " +
      "altura. Contra a vontade dele, só a raiz retira.",
    thisDevice: "este aparelho",
    requests: "Pedidos de retirada",
    request: (author: string, name: string) => `${author} pediu para retirar ${name}`,
    hoursLeft: (h: number) => `vale daqui a ${h} h, se ninguém cancelar`,
    alreadyValid: "já vale neste aparelho",
    noLongerApplies: "já não se aplica (quem pediu ou o visado saiu entretanto)",
    cancelled: "cancelado",
    members: "Membros",
    membersCut: (n: number, total: number) => `Mostram-se ${n} de ${total} membros.`,
    revokeByName: "Revogar outro, pelo nome ou pelo início da impressão:",
    revokedCut: (n: number) => `… e mais ${n}.`,
    unknown:
      "Nenhum membro reconhece este aparelho: pode ser um convite de uma cópia velha da lista. " +
      "Pede um convite novo a um administrador, ou sai desta família.",
    leave: "Sair da família",
    leaveConfirm: "Sair? (o ficheiro fica guardado)",
    administers: (admin: string) => `administra «${admin}»`,
    revokedAdministers: (name: string, admin: string) =>
      `${name} foi revogado mas guarda a chave de «${admin}»: retira-a em Administradores.`,
    revoked: "Revogados",
    logTitle: "Registo",
    logCut: (n: number, total: number) => `As ${n} mais recentes de ${total}.`,
    repair: "Reparar (guarda uma cópia do ficheiro como está)",
    repaired: (copy: string) => `Reparado. O ficheiro como estava ficou em ${copy}.`,
    actions: {
      requestRemoval: "Pedir retirada",
      removeNow: "Retirar já (com a raiz)",
      cancel: "Cancelar",
      cancelWithRoot: "Cancelar (com a raiz)",
      revoke: "Revogar",
      revokeConfirm: (name: string) => `Revogar ${name} para sempre?`,
      revokeNote:
        "Revogar um aparelho não retira um administrador: a chave de administração é outra, e tira-se com «Retirar».",
      revokeAdmin: (admin: string) =>
        `Este aparelho guarda a chave de «${admin}». Revogá-lo não a tira: retira também «${admin}» em Administradores.`,
      appointThis: "Tornar este aparelho administrador (com a raiz)",
    },
    invitation: {
      title: (name: string) => `${name} convidou este aparelho para a família`,
      from: (adminName: string, family: string, list: string) =>
        `Família ${family}, convite do administrador «${adminName}», lista de ${list}.`,
      body: "Compara este número com o que esse aparelho mostra. Só aceita se for igual.",
      accept: "É igual — entrar",
      reject: "Recusar",
    },
    enroll: {
      title: "Inscrever um aparelho",
      body:
        "Escolhe o aparelho. Ele tem de ter a app aberta, e recebe um convite para aceitar do lado dele.",
      none: "Nenhum aparelho à vista na rede local.",
      compare: (name: string) => `Compara este número com o que ${name} mostra nas Definições:`,
      equal: "É igual — inscrever",
      invited: (name: string) => `${name} ficou inscrito. Falta aceitar o convite nesse aparelho.`,
    },
    others:
      "As mudanças valem já neste aparelho. Os outros sabem delas quando receberem a lista.",
    root: {
      title: "A raiz da família",
      paper: "Código em papel",
      file: "Ficheiro cifrado",
      code: "Os 14 grupos (espaços e hífenes à vontade)",
      choose: "Escolher o ficheiro",
      chosen: "Ficheiro escolhido: é desta família.",
      password: "Palavra-passe do ficheiro",
      continue: "Continuar",
      opening: "A abrir (demora um pouco, de propósito)...",
    },
    log: {
      root: "a raiz",
      appoint: (q: string, a: string) => `${q} nomeou ${a} administrador`,
      enroll: (q: string, a: string) => `${q} inscreveu ${a}`,
      revoke: (q: string, a: string) => `${q} revogou ${a}`,
      validity: (q: string, d: string) => `${q} mudou a validade para ${d} dias`,
      neverExpires: (q: string) => `${q} pôs a lista a não expirar`,
      remove: (q: string, a: string) => `${q} retirou ${a} de administrador`,
      requestRemoval: (q: string, a: string) => `${q} pediu para retirar ${a}`,
      cancelRemoval: (q: string, a: string) => `${q} cancelou o pedido contra ${a}`,
      unknown: (q: string) => `${q} assinou um ato que esta versão não conhece`,
    },
  },
};
