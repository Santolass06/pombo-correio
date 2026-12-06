# Modelos TLA+

O TLC percorre todas as ordens possíveis dos passos de um protocolo, o que um
teste com temporizadores nunca cobre. Corre-os o `scripts/tla.sh` (também no
`scripts/test.sh`, se houver `java` e o `tla2tools.jar`).

## Cancel.tla: cancelar uma transferência

Quem envia e quem recebe, uma pessoa que pode cancelar de qualquer dos lados a
qualquer momento, avisos assinados que podem perder-se, o corte da ligação e a
resposta final do recetor. Modela `net/src/send.rs` (o cancelamento consulta-se
antes da resposta) e `net/src/receive.rs` (o fim do corpo, `End::Cancelled`).

| Propriedade | Diz | Resultado |
|---|---|---|
| `SentMeansReceived` | quem envia só diz «enviado» se o ficheiro foi publicado | vale |
| `ReceivedMeansWhole` | só se publica um ficheiro inteiro | vale |
| `BothSidesEnd` | os dois lados acabam sempre, mesmo com avisos perdidos | vale |
| `FinalStaysFinal` | um estado final não muda | vale |
| `SidesAgree` | nunca «cancelado» de um lado e «chegou» do outro | **não vale**, de propósito |

O contraexemplo de `SidesAgree` é a corrida que o diagrama de estados também
achou ([statechart.md](../statechart.md)): o recetor publica, e a pessoa
cancela do lado de quem envia antes de a resposta chegar. Quem envia diz
«cancelado» e quem recebe tem o ficheiro. É aceitável: o ficheiro está inteiro
e conferido, e cada lado diz a verdade do que viu. O `scripts/tla.sh` exige que
o TLC continue a achá-lo; se deixar de achar, o modelo deixou de descrever o
código.
