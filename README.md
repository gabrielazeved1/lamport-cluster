# lamport-cluster

[![ci](https://github.com/gabrielazeved1/lamport-cluster/actions/workflows/ci.yml/badge.svg)](https://github.com/gabrielazeved1/lamport-cluster/actions/workflows/ci.yml)

Cluster de três nós Rust, atrás de um Nginx, que ordena eventos de máquinas diferentes com
**relógios de Lamport**, sem depender da hora física de nenhuma delas. Cada nó roda no seu próprio
contêiner, guarda um contador lógico e troca mensagens HTTP com os outros pela rede interna do
Docker Compose.

O projeto inclui uma demonstração com uma cadeia de causa e efeito e eventos concorrentes, além de
três experimentos de falha (rajada de mensagens, nó parado e rede lenta), cada um com hipótese
escrita antes e evidência gravada depois.

Arquitetura, protocolo, alternativas (como a eleição Bully) e o que se ganha e perde com o Lamport
estão em [docs/arquitetura.md](docs/arquitetura.md).

## Sumário

- [Requisitos](#requisitos)
- [Subir o cluster](#subir-o-cluster)
- [Usar](#usar)
- [Rotas](#rotas)
- [Testes](#testes)
- [Demonstração e experimentos](#demonstração-e-experimentos)
- [Derrubar e recuperar um nó](#derrubar-e-recuperar-um-nó)
- [Limpar tudo](#limpar-tudo)
- [Configuração](#configuração)
- [CI](#ci)
- [Estrutura](#estrutura)

## Requisitos

| Ferramenta | Para quê |
|---|---|
| Docker 24+ com Compose v2 | subir o cluster |
| `curl` e `jq` | scripts de verificação, demonstração e experimentos |
| `make` (opcional) | atalhos; todo comando tem o equivalente em `docker compose` |
| Rust 1.85+ (opcional) | rodar os testes fora do Docker |

## Subir o cluster

```bash
make up
# ou
docker compose up -d --build --wait
```

O `--wait` só retorna quando os três nós e o Nginx passam no healthcheck. O Nginx só sobe depois que
os nós estão saudáveis (`depends_on: condition: service_healthy`).

```bash
docker compose ps
```

```
SERVICE   STATUS
nginx     Up (healthy)
rust-1    Up (healthy)
rust-2    Up (healthy)
rust-3    Up (healthy)
```

A única porta publicada é a do Nginx: `localhost:8080`. Para trocar, defina `HOST_PORT`.

## Usar

```bash
# rota geral: round-robin entre os nós
curl -s localhost:8080/estado          # {"no":1,"relogio":0,...}
curl -s localhost:8080/estado          # {"no":2,...}

# rota por nó: /no/N/ sempre chega ao nó N
curl -s -X POST localhost:8080/no/1/evento \
  -H 'content-type: application/json' -d '{"rotulo":"a"}'          # relogio 1

curl -s -X POST localhost:8080/no/1/enviar \
  -H 'content-type: application/json' -d '{"para":2,"rotulo":"m1"}'
# {"envio":{"relogio":2,...},"recebimento":{"relogio":3,...}}

# registros de todos os nós juntos, ordenados por (relógio, nó)
curl -s localhost:8080/linha-do-tempo | jq
```

## Rotas

Cada nó escuta na porta interna 8080.

| Método | Rota | Descrição |
|---|---|---|
| `GET` | `/health` | `200` se o processo está vivo |
| `GET` | `/estado` | número do nó, relógio atual, quantidade de eventos e pares |
| `POST` | `/evento` | evento local; corpo opcional `{"rotulo": "..."}` |
| `POST` | `/enviar` | `{"para": N, "rotulo": "..."}`; envia uma mensagem carimbada ao nó N |
| `GET` | `/registro` | eventos deste nó, na ordem em que aconteceram |
| `GET` | `/linha-do-tempo` | junta os registros de todos os nós e marca os pares concorrentes |
| `POST` | `/interno/mensagem` | recebimento de mensagem entre nós (o Nginx bloqueia com `403`) |

Respostas de erro: `400` (destino inválido), `403` (remetente desconhecido), `422` (rótulo com mais de
64 caracteres) e `502` (o destino não respondeu; o envio fica registrado, porque o relógio já
avançou).

## Testes

```bash
make test      # cd rust-app && cargo test
make lint      # cargo fmt --check, clippy -D warnings e shellcheck
```

- **Unidade**: regras do relógio, estado do nó, leitura da configuração e reconstrução da
  causalidade na linha do tempo.
- **Integração** (`rust-app/tests/cluster.rs`): sobe três nós no mesmo processo, cada um na sua
  porta, conversando por HTTP de verdade. Cobre o contrato, a troca de mensagens, as entradas
  inválidas, o destino fora do ar e a linha do tempo.
- **Ponta a ponta** (cluster no ar): `make verificar` confere o round-robin, as rotas por nó, o
  bloqueio de `/interno/` e as regras do relógio, tudo passando pelo Nginx.

## Demonstração e experimentos

Todos os scripts gravam as saídas em `evidencias/<data>-<nome>/`.

```bash
make demo      # scripts/demo.sh
```

A demonstração zera os relógios (reinicia os nós), gera 12 eventos com a cadeia
`a -> m1 -> b -> m2 -> c -> m3 -> e` e um evento `d` concorrente, imprime a linha do tempo e os pares
concorrentes e confere as regras do relógio:

```
L    no  id      tipo         detalhe                rotulo    vetor (reconstruido)
1    1   n1-1    local                               a          [1:1]
1    3   n3-1    local                               x          [3:1]
2    1   n1-2    envio        -> nó 2               m1         [1:2]
3    1   n1-3    local                               d          [1:3]
3    2   n2-1    recebimento  <- n1-2 (L=2)          m1         [1:2 2:1]
4    2   n2-2    local                               b          [1:2 2:2]
...
```

| Experimento | Comando | O que faz |
|---|---|---|
| 1. Rajada | `make rajada` | 40 envios simultâneos entre os nós 1 e 2 |
| 2. Nó parado | `make parar` | para o nó 2, segue com os outros e o religa |
| 3. Rede lenta | `make atraso` | atrasa em 300 ms a rede do nó 2 com `tc netem` |

Cada experimento grava `hipotese.txt` antes de rodar e `resultado.txt` depois. O experimento 3 usa a
imagem `nicolaka/netshoot` com `NET_ADMIN`, apenas na rede do contêiner alvo, e remove o atraso ao
terminar, mesmo se for interrompido.

## Derrubar e recuperar um nó

```bash
docker compose stop rust-2     # derruba o nó 2
curl -s localhost:8080/estado  # a rota geral continua respondendo pelos nós 1 e 3
curl -s -X POST localhost:8080/no/1/enviar \
  -H 'content-type: application/json' -d '{"para":2}'   # 502, mas o envio conta como evento

docker compose start rust-2    # recupera; o nó volta com relógio 0 e nova incarnação
```

## Limpar tudo

```bash
make down      # docker compose down --remove-orphans
make clean     # também remove a imagem local e as evidências geradas
```

## Configuração

Variáveis de cada nó, definidas no `docker-compose.yml`:

| Variável | Padrão | Descrição |
|---|---|---|
| `NODE_ID` | obrigatória | número do nó (maior que zero) |
| `PEERS` | vazio | demais nós, no formato `2=http://rust-2:8080,3=http://rust-3:8080` |
| `PORT` | `8080` | porta interna |
| `PEER_TIMEOUT_MS` | `2000` | tempo máximo de espera por outro nó |
| `RUST_LOG` | `info` | nível de log |

No host: `HOST_PORT` (padrão `8080`) muda a porta publicada do Nginx.

## CI

O workflow [`.github/workflows/ci.yml`](.github/workflows/ci.yml) roda em todo push e pull request:

1. **rust**: `cargo fmt --check`, `clippy -D warnings` e `cargo test`;
2. **lint**: `shellcheck`, validação do compose e `nginx -t`;
3. **e2e**: sobe o cluster com `docker compose up --wait`, roda `verificar.sh`, `demo.sh` e os
   experimentos 1 e 2, e publica `evidencias/` como artefato.

O Dependabot acompanha as dependências do Cargo, a imagem base e as actions.

## Estrutura

```
docker-compose.yml   três nós + nginx numa rede bridge própria
nginx/nginx.conf     entrada única, round-robin, rotas /no/N/, bloqueio de /interno/
rust-app/            nó em Rust (axum + tokio + reqwest)
  src/clock.rs       relógio de lamport
  src/node.rs        estado do nó: relógio + registro de eventos, sem i/o
  src/http.rs        rotas e proteção do estado (mutex)
  src/peers.rs       cliente http para os outros nós
  src/timeline.rs    junta registros e reconstrói a causalidade (observação)
  tests/cluster.rs   testes de integração com três nós reais
scripts/             verificar, demo e experimentos
evidencias/          saídas dos scripts (não versionadas)
docs/arquitetura.md  arquitetura, protocolo, alternativas e trade-offs
```
