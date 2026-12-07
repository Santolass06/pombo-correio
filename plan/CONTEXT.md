# O plano — por onde começar

**Agora:** o S7 (pertença e administração) e o S7b (código em inglês) estão na
`main` desde 2026-12-06. O próximo é o S7c, o envelope híbrido pós-quântico,
já desenhado ([s07c-post-quantum-envelope.md](sprints/s07c-post-quantum-envelope.md));
depois o S7d (assinaturas ML-DSA), os vetores fixos e a reinstalação única
([roadmap.md](roadmap.md)).

| Para | Abre |
|---|---|
| a ordem dos sprints e o que depende de quê | [roadmap.md](roadmap.md) |
| o estado de cada sprint | [sprints/_index.md](sprints/_index.md) |
| o desenho de um sprint | `sprints/sNN-….md` (o S7 é uma pasta: [sprints/s07/CONTEXT.md](sprints/s07/CONTEXT.md)) |
| como se trabalha, com a fundamentação | [rules.md](rules.md) |
| o que já custou caro | [pitfalls.md](pitfalls.md) |
| requisitos, arquitetura, riscos | [architecture.md](architecture.md) |
| ideias ainda sem sprint | [ideas.md](ideas.md) |
| o rumo de novembro e a auditoria de dezembro | [audit-2026-12-01.md](audit-2026-12-01.md) |
| o que se descobriu e resolveu pelo caminho | [history.md](history.md) |

Um sprint novo é uma cópia de [_templates/sprint.md](_templates/sprint.md). O
índice dos sprints gera-se, não se edita: `python3 -I plan/_tools/index.py plan/sprints`.
`python3 -I plan/_tools/links.py . --skip target` confere que todos os links
resolvem (corre no `scripts/test.sh`). O código não cita o plano: não tem
comentários ([rules.md](rules.md), regra 14).

Até 2026-12-06 tudo isto era um só `PLANO.md`; os títulos antigos levam ao
ficheiro novo pela tabela que lá ficou.
