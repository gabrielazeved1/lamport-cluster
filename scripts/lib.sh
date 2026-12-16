#!/usr/bin/env bash
# shellcheck disable=SC2034
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 1

HOST_PORT="${HOST_PORT:-8080}"
BASE="http://localhost:${HOST_PORT}"
NOS="1 2 3"

if [ -t 1 ]; then R=$'\e[31m'; G=$'\e[32m'; Y=$'\e[33m'; C=$'\e[36m'; B=$'\e[1m'; N=$'\e[0m'; else R=; G=; Y=; C=; B=; N=; fi
info()  { echo "${C}[info]${N} $*"; }
ok()    { echo "${G}[ ok ]${N} $*"; }
warn()  { echo "${Y}[aviso]${N} $*" >&2; }
die()   { echo "${R}[erro]${N} $*" >&2; exit 1; }
titulo(){ echo; echo "${B}== $* ==${N}"; }
need()  { command -v "$1" >/dev/null 2>&1 || die "'$1' não encontrado. ${2:-}"; }
uso()   { echo "uso:"; echo "${USO:-  sem ajuda disponível}"; }

exigir_cluster() {
  need curl
  need jq "instale com: brew install jq (macos) ou apt install jq"
  curl -fsS "$BASE/nginx-health" >/dev/null 2>&1 \
    || die "cluster fora do ar em $BASE. rode: docker compose up -d --build --wait"
}

# api <metodo> <caminho> [json]
api() {
  if [ -n "${3:-}" ]; then
    curl -sS -X "$1" -H 'content-type: application/json' -d "$3" "$BASE$2"
  else
    curl -sS -X "$1" "$BASE$2"
  fi
}

# evento <no> <rotulo>
evento() { api POST "/no/$1/evento" "{\"rotulo\":\"$2\"}"; }

# enviar <de> <para> <rotulo>
enviar() { api POST "/no/$1/enviar" "{\"para\":$2,\"rotulo\":\"$3\"}"; }

relogio() { api GET "/no/$1/estado" | jq -r '.relogio'; }

# esperar_saude <servico...>: aguarda o healthcheck sem recriar contêineres
esperar_saude() {
  local s id st i
  for s in "$@"; do
    i=0
    while :; do
      id="$(docker compose ps -q "$s" 2>/dev/null)"
      st="$(docker inspect -f '{{.State.Health.Status}}' "$id" 2>/dev/null)"
      [ "$st" = healthy ] && break
      i=$((i + 1)); [ "$i" -gt 30 ] && die "$s não ficou saudável (estado: ${st:-ausente})"
      sleep 1
    done
  done
}

# reinicia os nós para começar com relógios zerados (o estado é só em memória)
reiniciar_nos() {
  info "reiniciando rust-1, rust-2 e rust-3 para zerar os relógios"
  docker compose restart rust-1 rust-2 rust-3 >/dev/null 2>&1
  esperar_saude rust-1 rust-2 rust-3
  local n
  for n in $NOS; do
    curl -fsS "$BASE/no/$n/health" >/dev/null 2>&1 || { sleep 2; curl -fsS "$BASE/no/$n/health" >/dev/null || die "nó $n não responde via nginx"; }
  done
}

# cria e imprime evidencias/<data>-<nome>
dir_evidencia() {
  local d
  d="evidencias/$(date -u +%Y%m%d-%H%M%S)-$1"
  mkdir -p "$d"
  echo "$d"
}

# registra o comando e a resposta em <dir>/comandos.log
passo() {
  local dir="$1"; shift
  local desc="$1"; shift
  local out
  out="$("$@")"
  printf '%s %s\n  %s\n' "$(date -u +%H:%M:%S)" "$desc" "$out" >> "$dir/comandos.log"
  echo "  $desc"
}

salvar_estado() {
  local dir="$1" n
  for n in $NOS; do
    api GET "/no/$n/estado" | jq . > "$dir/estado-no$n.json" 2>/dev/null || echo '{"erro":"indisponível"}' > "$dir/estado-no$n.json"
    api GET "/no/$n/registro" | jq . > "$dir/registro-no$n.json" 2>/dev/null || echo '[]' > "$dir/registro-no$n.json"
  done
}

# imprime a linha do tempo de um json salvo de /linha-do-tempo
tabela_linha() {
  jq -r '
    def det: if .tipo == "envio" then "-> nó \(.para)"
             elif .tipo == "recebimento" then "<- \(.origem) (L=\(.relogio_recebido))"
             else "" end;
    .eventos[] | [ .relogio, .no, .id, .tipo, det, (.rotulo // ""),
                   ([.vetor | to_entries[] | "\(.key):\(.value)"] | join(" ")) ] | @tsv' "$1" |
  awk -F'\t' 'BEGIN { printf "%-4s %-3s %-7s %-12s %-22s %-10s %s\n", "L", "no", "id", "tipo", "detalhe", "rotulo", "vetor (reconstruido)" }
              { printf "%-4s %-3s %-7s %-12s %-22s %-10s [%s]\n", $1, $2, $3, $4, $5, $6, $7 }'
}

tabela_concorrentes() {
  jq -r '
    (.eventos | map({key: .id, value: "\(.id)(L=\(.relogio)\(if .rotulo then ",\(.rotulo)" else "" end))"}) | from_entries) as $r
    | if .concorrentes == null then "(muitos eventos: pares omitidos)"
      else (.concorrentes | length | "pares concorrentes: \(.)"),
           (.concorrentes[] | "  \($r[.[0]]) || \($r[.[1]])")
      end' "$1"
}

# confere as regras do relógio num /registro (ordem de inserção); imprime as violações
checar_registro() {
  jq -r '
    . as $r
    | (range(1; length) | select($r[.].relogio <= $r[. - 1].relogio)
       | "relógio não cresceu: \($r[. - 1].id) -> \($r[.].id)"),
      ($r[] | select(.tipo == "recebimento" and .relogio <= .relogio_recebido)
       | "recebimento \(.id) com L=\(.relogio) <= L da mensagem \(.relogio_recebido)")' "$1"
}
