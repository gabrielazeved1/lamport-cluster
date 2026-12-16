# Arquitetura

Este documento explica como o cluster é montado, como o relógio de Lamport foi implementado, quais
eram as alternativas e o que se ganha e se perde com a escolha feita.

## Sumário

1. [Visão geral](#1-visão-geral)
2. [Caminho de uma requisição](#2-caminho-de-uma-requisição)
3. [O nó por dentro](#3-o-nó-por-dentro)
4. [Protocolo do relógio de Lamport](#4-protocolo-do-relógio-de-lamport)
5. [Linha do tempo e concorrência](#5-linha-do-tempo-e-concorrência)
6. [Garantias](#6-garantias)
7. [Experimentos](#7-experimentos)
8. [Alternativas](#8-alternativas)
9. [O que ganhamos e o que perdemos com Lamport](#9-o-que-ganhamos-e-o-que-perdemos-com-lamport)
10. [Limitações](#10-limitações)
11. [Referências](#11-referências)

## 1. Visão geral

```mermaid
flowchart LR
  cliente([cliente]) -->|":8080"| nginx
  subgraph rede["rede bridge 'cluster'"]
    nginx["nginx<br/>entrada única"]
    r1["rust-1<br/>NODE_ID=1"]
    r2["rust-2<br/>NODE_ID=2"]
    r3["rust-3<br/>NODE_ID=3"]
    nginx --> r1 & r2 & r3
    r1 <-.->|/interno/mensagem| r2
    r2 <-.->|/interno/mensagem| r3
    r1 <-.->|/interno/mensagem| r3
  end
```

A linha cheia é o caminho do cliente. A tracejada é a troca de mensagens entre os nós, que só
acontece na rede interna.

| Contêiner | Imagem | Papel |
|---|---|---|
| `nginx` | `nginx:1.27-alpine` | única porta publicada; round-robin na rota geral e uma rota por nó (`/no/N/`) |
| `rust-1..3` | `lamport-node:local` (mesma imagem) | nós do algoritmo; configurados por `NODE_ID` e `PEERS` |

Decisões de contêiner:

- **Imagem em duas etapas**: compila em `rust:1.100-slim-bookworm` e roda em
  `gcr.io/distroless/cc-debian12:nonroot`, que não tem shell nem gerenciador de pacotes, com usuário
  sem privilégios. A camada de dependências fica em cache separada do código.
- **Healthcheck sem curl**: o próprio binário responde `--healthcheck`, abrindo uma conexão TCP para
  `/health`. O Nginx só sobe quando os três nós estão saudáveis.
- **Endurecimento**: sistema de arquivos somente leitura, `cap_drop: ALL` e `no-new-privileges`.
  O nó não precisa escrever em disco nem de nenhuma capacidade do kernel.
- **Sem `restart:`**: a ideia é observar a falha, não escondê-la.

**Pontos únicos de falha.** O Nginx é a única entrada: se ele cair, o cluster fica inacessível de
fora, embora os nós continuem trocando mensagens entre si. O host e o daemon do Docker também são
pontos únicos, porque tudo roda numa máquina só. Num laboratório isso é aceitável; em produção
haveria mais de um balanceador (com IP flutuante ou DNS) e nós espalhados por máquinas diferentes.

## 2. Caminho de uma requisição

```
curl localhost:8080/no/1/enviar
  -> docker publica 8080 do host na porta 80 do nginx
  -> nginx casa "location /no/1/" e repassa para o upstream no_1, cortando o prefixo /no/1
  -> rust-1 recebe POST /enviar, avança o relógio, registra o envio e libera o mutex
  -> rust-1 faz POST http://rust-2:8080/interno/mensagem (dns interno do docker)
  -> rust-2 aplica max(local, msg) + 1, registra o recebimento e responde
  -> rust-1 devolve {envio, recebimento} ao nginx, que devolve ao curl
```

Detalhes do `nginx.conf` (cada diretiva está comentada no arquivo):

- `resolver 127.0.0.11` com `server ... resolve`: o Nginx volta a resolver o nome do nó, porque um
  contêiner religado pode receber outro IP.
- `proxy_next_upstream error timeout`: se um nó estiver fora, a rota geral tenta o próximo. O Nginx
  **não repete `POST`**, então um evento nunca é registrado duas vezes por causa de um retry.
- `/interno/` responde `403` na entrada pública: só os nós falam entre si. Além disso, o nó recusa
  mensagens de remetentes que não estão em `PEERS`.
- Timeouts: conexão 1 s, leitura 5 s (cobre `/enviar` e `/linha-do-tempo`, que esperam até
  `PEER_TIMEOUT_MS = 2 s` por outro nó).

## 3. O nó por dentro

```
rust-app/src
  clock.rs     LamportClock: tick() e receive(remoto). puro, sem dependências
  node.rs      Node: relógio + registro de eventos. puro: não sabe de http nem de rede
  http.rs      rotas axum; dono do Mutex<Node>
  peers.rs     cliente http (reqwest) para os outros nós
  timeline.rs  junta registros e reconstrói a causalidade
  config.rs    leitura e validação de NODE_ID, PEERS, PORT, PEER_TIMEOUT_MS
  main.rs      arranque, logs e desligamento gracioso no SIGTERM
```

A regra do algoritmo fica em `clock.rs` e `node.rs`, sem I/O. Por isso ela é testada com testes de
unidade comuns, e a camada HTTP só decide quando chamar cada operação.

**Concorrência.** O axum atende requisições em várias threads, então o estado do nó fica num
`std::sync::Mutex<Node>`. As seções críticas são curtas e **nunca atravessam um `.await`**:

```rust
let (event, msg) = st.node().send_event(to, label, now);  // trava, avança, registra, solta
st.peers.deliver(to, &msg).await                          // rede, sem o lock
```

Se o lock ficasse preso durante a chamada de rede, dois nós enviando um ao outro ao mesmo tempo
ficariam travados até o tempo limite, cada um esperando o outro liberar o lock para receber. Avançar o relógio e registrar o
evento numa única seção crítica garante que dois eventos do mesmo nó nunca recebam o mesmo valor.

**Envio que falha.** Se o destino não responde, o envio continua registrado e o cliente recebe `502`.
O relógio já avançou, e o envio aconteceu do ponto de vista do remetente. Na linha do tempo isso
aparece como um envio sem recebimento, que é exatamente como uma mensagem perdida se parece.

**Incarnação.** O estado fica só em memória. Cada execução do processo tem uma `incarnacao` (o
instante da partida), que vai em cada evento e em cada mensagem. Assim, um nó religado que volta a
numerar `n2-1` não é confundido com a execução anterior.

## 4. Protocolo do relógio de Lamport

Regras, aplicadas por cada nó:

1. **Evento local**: `L = L + 1`.
2. **Envio**: `L = L + 1` e a mensagem leva `L`.
3. **Recebimento** de uma mensagem com `Lm`: `L = max(L, Lm) + 1`.

Mensagem trocada (`POST /interno/mensagem`):

```json
{ "de": 1, "incarnacao": 1797436706318, "evento": "n1-2", "relogio": 2, "rotulo": "m1" }
```

Caso principal, o exemplo do enunciado:

```mermaid
sequenceDiagram
  participant C as cliente
  participant N1 as rust-1
  participant N2 as rust-2
  C->>N1: POST /evento
  Note over N1: L = 0 + 1 = 1
  C->>N1: POST /enviar {para: 2}
  Note over N1: L = 1 + 1 = 2
  N1->>N2: POST /interno/mensagem {relogio: 2}
  Note over N2: L = max(0, 2) + 1 = 3
  N2-->>N1: evento de recebimento (L=3)
  N1-->>C: {envio: L=2, recebimento: L=3}
```

Leituras (`/estado`, `/registro`, `/linha-do-tempo`) não são eventos e não avançam o relógio.

## 5. Linha do tempo e concorrência

`/linha-do-tempo` busca o `/registro` de todos os nós, junta e ordena por `(relógio, número do nó)`.
Essa é a **ordem total** de Lamport: o relógio respeita a causalidade e o número do nó desempata.

O relógio de Lamport sozinho **não detecta concorrência**: `L(a) < L(b)` não diz se `a` causou `b`.
Para mostrar isso, a linha do tempo reconstrói, fora do protocolo, um **relógio vetorial** para cada
evento, a partir dos registros (ordem de cada nó + pares envio/recebimento). Com vetores,
`a || b` quando nenhum dos dois é menor ou igual ao outro.

Isso é uma ferramenta de observação: os nós continuam trocando só o número de Lamport. Ela permite
mostrar, por exemplo, que na demonstração o evento `d` (L=3) do nó 1 vem antes de `b` (L=4) na ordem
de Lamport, mas os dois são concorrentes: nenhum causou o outro.

## 6. Garantias

| Garantimos | Não garantimos |
|---|---|
| se `a` aconteceu antes de `b`, então `L(a) < L(b)` | a recíproca: `L(a) < L(b)` não implica que `a` causou `b` |
| relógio estritamente crescente dentro de um nó (enquanto ele não reinicia) | detectar concorrência só com o número de Lamport |
| ordem total `(L, nó)` igual em qualquer nó que olhe os mesmos registros | que essa ordem corresponda à hora física |
| todo recebimento fica acima do valor da mensagem | entrega da mensagem: sem retry, uma mensagem perdida fica perdida |
| um evento não é duplicado por retry do Nginx | relógio monotônico após reinício: o estado é só em memória |

## 7. Experimentos

Execução local de 16/12/2026. Os números mudam a cada execução; as evidências ficam em `evidencias/`.

| # | Hipótese | Observado | Conclusão |
|---|---|---|---|
| 1 | se os nós 1 e 2 trocarem 40 mensagens ao mesmo tempo, as regras do relógio continuam valendo, porque o mutex serializa cada nó | 80 eventos, 0 erros, 0 violações; 23 valores de L repetidos entre nós e 55 pares concorrentes | confere: o mutex protege cada nó; empates entre nós são normais e resolvidos pelo número do nó |
| 2 | se o nó 2 parar, os outros seguem, o envio para ele falha mas conta como evento, e ele volta com L=0 | `502` no envio, os nós 1 e 3 continuam; o nó 2 volta com L=0 e salta para L=8 na primeira mensagem | confere; o reinício quebra a monotonicidade local, e a incarnação evita confundir execuções |
| 3 | se a rede do nó 2 atrasar 300 ms, os envios demoram mais, mas a ordem lógica continua causal | envio 1→2 de 3,7 ms para 310 ms; regras respeitadas; 2 eventos com hora física fora da ordem de Lamport | confere: a ordem de Lamport segue a causalidade, não o relógio de parede |

## 8. Alternativas

### Eleição Bully

Resolve outro problema: **manter um líder vivo e conhecido por todos**. Os nós se numeram, e o líder
manda batimentos periódicos. Quem deixa de receber batimentos abre uma eleição perguntando aos nós de
número maior; se nenhum responde, declara-se líder e avisa todos (`Coordenador`).

- Precisa de **detector de falhas por tempo limite**, que é só uma suspeita: um líder lento parece
  morto. Sob partição de rede, cada lado pode eleger o seu líder (dois líderes).
- Na troca de líder há uma janela sem líder ou com dois.
- Faz sentido quando existe um papel único: escrever num recurso, agendar tarefas, ser primário.

### Relógios vetoriais

Cada nó guarda um vetor com um contador por nó, e a mensagem leva o vetor inteiro. Com isso dá para
**decidir se dois eventos são concorrentes**, que é exatamente o que o Lamport não faz. O custo é que
a mensagem e o estado crescem com o número de nós (O(N)). A ferramenta de linha do tempo deste
projeto reconstrói esses vetores depois, só para observação.

### Relógio lógico híbrido (HLC)

Combina a hora física com um contador lógico. Mantém a garantia causal do Lamport e fica próximo da
hora real, o que permite consultas do tipo "o que aconteceu até 10h". É usado em bancos distribuídos
(CockroachDB, YugabyteDB). Depende de os relógios físicos estarem razoavelmente sincronizados (NTP).

### Relógio físico sincronizado

Usar a hora de cada máquina, sincronizada por NTP ou PTP. É simples, mas o desvio entre máquinas
(milissegundos com NTP) pode inverter eventos causalmente ligados. O Spanner (TrueTime) contorna isso
com intervalos de incerteza e espera ativa, o que exige hardware dedicado.

### Consenso (Raft, Paxos)

Se o objetivo fosse que todos os nós **concordassem** com uma sequência única de operações
(replicação de estado), o caminho seria um algoritmo de consenso. Ele tolera falhas com maioria
(quórum) e evita dois líderes, mas custa várias rodadas de mensagens por decisão e para de aceitar
escritas sem maioria.

## 9. O que ganhamos e o que perdemos com Lamport

**Ganhamos**

- **Simplicidade**: um inteiro por nó, três regras e um campo a mais em cada mensagem.
- **Custo constante**: estado e mensagem não crescem com o número de nós.
- **Independência da hora física**: nada a sincronizar; o experimento 3 mostra a ordem lógica
  correta mesmo com a rede lenta.
- **Sem coordenação**: não há líder, quórum nem rodada extra; um nó parado não impede os outros de
  continuar (experimento 2).
- **Ordem total determinística**: qualquer nó que veja os mesmos registros chega à mesma ordem
  `(L, nó)`, que serve de base para exclusão mútua (Ricart-Agrawala) ou filas replicadas.

**Perdemos**

- **Detecção de concorrência**: `L(a) < L(b)` não distingue "causou" de "aconteceu em paralelo".
  Foi preciso reconstruir vetores à parte para mostrar isso.
- **Ligação com o tempo real**: L=57 não diz quando algo aconteceu.
- **Ordem arbitrária entre concorrentes**: o desempate pelo número do nó é determinístico, mas não
  tem significado (o nó 1 sempre "ganha").
- **Tolerância a reinício**: sem persistência, o nó volta com L=0. Corrigir isso exige gravar o
  relógio em disco antes de cada evento.
- **Liderança e acordo**: Lamport ordena eventos; não elege ninguém nem garante que todos vejam as
  mesmas mensagens. Para isso servem Bully ou consenso.

| Critério | Lamport | Vetorial | HLC | Bully |
|---|---|---|---|---|
| problema | ordenar eventos | ordenar e detectar concorrência | ordenar perto da hora real | ter um líder |
| tamanho da mensagem | O(1) | O(N) | O(1) | O(1) |
| detecta concorrência | não | sim | não | não se aplica |
| depende de hora física | não | não | sim (limitada) | sim (tempos limite) |
| comportamento sob partição | segue funcionando | segue funcionando | segue funcionando | pode eleger dois líderes |

## 10. Limitações

- Estado só em memória: reinício zera o relógio e o registro.
- Sem retransmissão: uma mensagem que não chega não é reenviada.
- Registro limitado a 10 000 eventos por nó; os mais antigos são descartados (contados em
  `descartados`).
- Pares concorrentes só são calculados até 500 eventos na linha do tempo (custo quadrático).
- Nginx, host e daemon do Docker são pontos únicos de falha.

## 11. Referências

LAMPORT, L. Time, clocks, and the ordering of events in a distributed system. **Communications of the
ACM**, v. 21, n. 7, p. 558-565, 1978.

GARCIA-MOLINA, H. Elections in a distributed computing system. **IEEE Transactions on Computers**,
v. C-31, n. 1, p. 48-59, 1982.

FIDGE, C. J. Timestamps in message-passing systems that preserve the partial ordering. In:
AUSTRALIAN COMPUTER SCIENCE CONFERENCE, 11., 1988, Brisbane. **Proceedings** [...]. p. 56-66.

MATTERN, F. Virtual time and global states of distributed systems. In: **Parallel and Distributed
Algorithms**. Amsterdam: North-Holland, 1989. p. 215-226.

KULKARNI, S. S. et al. Logical physical clocks. In: **Principles of Distributed Systems (OPODIS
2014)**. Cham: Springer, 2014. p. 17-32.

FISCHER, M. J.; LYNCH, N. A.; PATERSON, M. S. Impossibility of distributed consensus with one faulty
process. **Journal of the ACM**, v. 32, n. 2, p. 374-382, 1985.

TANENBAUM, A. S.; VAN STEEN, M. **Sistemas distribuídos**: princípios e paradigmas. 2. ed. São
Paulo: Pearson Prentice Hall, 2007.

COULOURIS, G. et al. **Sistemas distribuídos**: conceitos e projeto. 5. ed. Porto Alegre: Bookman,
2013.
