---
status: planeado
---

# S9 — Navegador: convidados por link ou QR, e iPhone

### S9 — Navegador: convidados por link ou QR, e iPhone

- [ ] `core` para wasm32.
- [ ] **Enviar a um convidado:** `https://dominio/d/<id>#<chave>`.
- [ ] **Receber de um convidado:** um link teu com a tua chave pública; o browser
      cifra para ti antes de enviar.
- [ ] QR para os dois sentidos.
- [ ] **Convite à família à distância** por link ou código curto (estilo
      TeamViewer): uso único, dura **no máximo 3 h**, e quem convida confirma o
      número do aparelho que entra antes de assinar. Um código curto nunca é
      chave de cifra (forçava-se offline); só serve através de um PAKE (CPace),
      com um palpite por tentativa e limite de tentativas no relay.
- [ ] App web no iPhone: instalação, notificações, envio pela app Ficheiros
      (contorna a conversão HEIC→JPEG).

**Privacidade:** a chave vai depois do `#`, que o browser não envia ao servidor.
Só pelo relay, nunca pela rede local; só membros criam links (o Firefox Send
fechou em 2020 por abuso de envios sem autenticação); uso único, prazo, limite de
descargas, de tamanho e de débito; PIN opcional enviado por outro canal. **Limites:** o relay vê tamanhos,
horas e IPs; o convidado vê o domínio e o IP do servidor; quem controlar o
servidor pode servir código adulterado à página. O canal por onde envias o link
(mensagens) vê a chave, daí o PIN.
