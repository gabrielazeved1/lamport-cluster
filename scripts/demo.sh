#!/usr/bin/env bash
. "$(dirname "$0")/lib.sh"
USO="  scripts/demo.sh                 zera os relógios e roda a demonstração
  scripts/demo.sh --sem-reiniciar mantém o estado atual dos nós"
case "${1:-}" in
  -h|--help) uso; exit 0;;
  --sem-reiniciar) REINICIAR=0;;
  "") REINICIAR=1;;
  *) uso; exit 1;;
esac

exigir_cluster
[ "$REINICIAR" = 1 ] && reiniciar_nos
DIR="$(dir_evidencia demo)"
info "evidências em $DIR"

titulo "1. evento isolado no nó 3 (não se relaciona com a cadeia)"
passo "$DIR" "nó 3: evento x"            evento 3 x

titulo "2. cadeia de causa e efeito: a -> m1 -> b -> m2 -> c -> m3 -> e"
passo "$DIR" "nó 1: evento a"            evento 1 a
passo "$DIR" "nó 1 envia m1 ao nó 2"     enviar 1 2 m1
passo "$DIR" "nó 2: evento b"            evento 2 b
passo "$DIR" "nó 2 envia m2 ao nó 3"     enviar 2 3 m2
passo "$DIR" "nó 3: evento c"            evento 3 c

titulo "3. evento d no nó 1, concorrente com b e c"
passo "$DIR" "nó 1: evento d"            evento 1 d

titulo "4. fecha o ciclo"
passo "$DIR" "nó 3 envia m3 ao nó 1"     enviar 3 1 m3
passo "$DIR" "nó 1: evento e"            evento 1 e

salvar_estado "$DIR"
api GET /linha-do-tempo | jq . > "$DIR/linha-do-tempo.json"

titulo "linha do tempo, ordenada por (relógio, nó)"
tabela_linha "$DIR/linha-do-tempo.json" | tee "$DIR/linha-do-tempo.txt"

titulo "concorrência (detectada pelos vetores reconstruídos, não pelo lamport)"
tabela_concorrentes "$DIR/linha-do-tempo.json" | tee "$DIR/concorrentes.txt"

titulo "checagem das regras"
violacoes=""
for n in $NOS; do violacoes="$violacoes$(checar_registro "$DIR/registro-no$n.json")"; done
if [ -z "$violacoes" ]; then
  ok "relógio estritamente crescente em cada nó e todo recebimento maior que a mensagem" | tee "$DIR/checagem.txt"
else
  echo "$violacoes" | tee "$DIR/checagem.txt"; die "regras violadas"
fi
echo
ok "total de eventos: $(jq '.eventos | length' "$DIR/linha-do-tempo.json")"
