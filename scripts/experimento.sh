#!/usr/bin/env bash
. "$(dirname "$0")/lib.sh"
USO="  scripts/experimento.sh rajada [n]   n mensagens simultâneas entre os nós 1 e 2 (padrão 40)
  scripts/experimento.sh parar        para o nó 2, segue com os outros e religa
  scripts/experimento.sh atraso [ms]  atrasa a rede do nó 2 com tc netem (padrão 300)"

NETSHOOT="nicolaka/netshoot:v0.13"

hipotese() {
  echo "$1" > "$DIR/hipotese.txt"
  titulo "hipótese"
  echo "  $1"
}

fechar() {
  salvar_estado "$DIR"
  api GET /linha-do-tempo | jq . > "$DIR/linha-do-tempo.json"
  local v="" n
  for n in $NOS; do v="$v$(checar_registro "$DIR/registro-no$n.json")"; done
  titulo "resultado"
  {
    echo "eventos na linha do tempo: $(jq '.eventos | length' "$DIR/linha-do-tempo.json")"
    echo "nós indisponíveis na coleta: $(jq -c '.indisponiveis' "$DIR/linha-do-tempo.json")"
    jq -r 'if .concorrentes then "pares concorrentes: \(.concorrentes | length)" else "pares concorrentes: omitidos" end' "$DIR/linha-do-tempo.json"
    if [ -z "$v" ]; then echo "regras do relógio: respeitadas em todos os nós"; else echo "violações:"; echo "$v"; fi
    printf '%s\n' "$@"
  } | tee "$DIR/resultado.txt"
  echo
  info "evidências em $DIR"
}

rajada() {
  local total="${1:-40}" i
  DIR="$(dir_evidencia exp-rajada)"
  hipotese "se os nós 1 e 2 trocarem $total mensagens ao mesmo tempo, então o relógio de cada nó continua estritamente crescente e todo recebimento fica acima do valor da mensagem, porque cada nó serializa o relógio num mutex e aplica max(local, msg) + 1."
  reiniciar_nos
  titulo "disparando $total envios em paralelo"
  for i in $(seq 1 "$total"); do
    if [ $((i % 2)) -eq 0 ]; then enviar 1 2 "r$i" > "$DIR/envio-$i.json" &
    else enviar 2 1 "r$i" > "$DIR/envio-$i.json" &
    fi
  done
  wait
  local falhas
  falhas="$(cat "$DIR"/envio-*.json | jq -s '[.[] | select(.erro)] | length')"
  local repetidos
  fechar "envios com erro: $falhas de $total" \
         "relógio final: nó 1 = $(relogio 1), nó 2 = $(relogio 2)"
  repetidos="$(jq -r '[.eventos | group_by(.relogio)[] | select(length > 1)] | length' "$DIR/linha-do-tempo.json")"
  echo "valores de L compartilhados por eventos de nós diferentes: $repetidos (desempate pelo número do nó)" | tee -a "$DIR/resultado.txt"
}

parar() {
  DIR="$(dir_evidencia exp-parar)"
  hipotese "se o nó 2 parar, então os nós 1 e 3 seguem trocando mensagens, o envio ao nó 2 falha (502) mas conta como evento, e ao religar o nó 2 volta com relógio 0 e nova incarnação, porque o estado fica só em memória; a primeira mensagem recebida o faz saltar para além do remetente."
  reiniciar_nos
  passo "$DIR" "nó 1: evento antes"               evento 1 antes
  passo "$DIR" "nó 1 envia ao nó 2"                enviar 1 2 m1
  passo "$DIR" "nó 2: relógio antes de parar"     relogio 2
  titulo "parando o nó 2"
  docker compose stop rust-2 >/dev/null 2>&1
  passo "$DIR" "nó 1 envia ao nó 2 (deve falhar)" enviar 1 2 perdida
  passo "$DIR" "nó 1 envia ao nó 3"                enviar 1 3 m2
  passo "$DIR" "nó 3: evento"                      evento 3 durante
  api GET /linha-do-tempo | jq . > "$DIR/linha-do-tempo-sem-no2.json"
  titulo "religando o nó 2"
  docker compose start rust-2 >/dev/null 2>&1
  esperar_saude rust-2
  local depois_religar
  depois_religar="$(relogio 2)"
  passo "$DIR" "nó 3 envia ao nó 2"                enviar 3 2 volta
  fechar "relógio do nó 2 logo após religar: $depois_religar" \
         "relógio do nó 2 após receber do nó 3: $(relogio 2)" \
         "o envio 'perdida' aparece na linha do tempo sem recebimento correspondente"
}

atraso() {
  local ms="${1:-300}" alvo t0 t1
  DIR="$(dir_evidencia exp-atraso)"
  hipotese "se a rede do nó 2 atrasar ${ms} ms, então os envios para ele demoram mais, mas a ordem de lamport continua respeitando a causalidade, porque o relógio depende só da ordem das mensagens e não da hora física."
  need docker
  alvo="$(docker compose ps -q rust-2)"
  [ -n "$alvo" ] || die "rust-2 não está no ar"
  reiniciar_nos
  alvo="$(docker compose ps -q rust-2)"
  docker image inspect "$NETSHOOT" >/dev/null 2>&1 || docker pull -q "$NETSHOOT" >/dev/null || die "não foi possível baixar $NETSHOOT"
  netem() { docker run --rm --cap-add NET_ADMIN --network "container:$alvo" "$NETSHOOT" tc qdisc "$1" dev eth0 root ${2:+netem delay "$2"} 2>&1; }
  # garante que o atraso sai mesmo se o script for interrompido
  trap 'netem del >/dev/null' EXIT

  t0="$(curl -s -o /dev/null -w '%{time_total}' -X POST -H 'content-type: application/json' -d '{"para":2}' "$BASE/no/1/enviar")"
  netem add "${ms}ms" > "$DIR/netem.txt" || die "tc netem falhou (veja $DIR/netem.txt)"
  info "atraso de ${ms} ms aplicado na saída do nó 2"

  titulo "nó 1 envia ao nó 2 enquanto o nó 3 faz eventos locais"
  enviar 1 2 lento > "$DIR/envio-lento.json" &
  passo "$DIR" "nó 3: evento durante o atraso" evento 3 durante
  passo "$DIR" "nó 3 envia ao nó 1"            enviar 3 1 rapida
  wait
  t1="$(curl -s -o /dev/null -w '%{time_total}' -X POST -H 'content-type: application/json' -d '{"para":2}' "$BASE/no/1/enviar")"
  netem del >/dev/null
  trap - EXIT

  local fora
  fechar "tempo de um envio 1->2 sem atraso: ${t0}s" \
         "tempo de um envio 1->2 com atraso: ${t1}s"
  fora="$(jq -r '[.eventos[]] | [range(1; length) as $i | select(.[$i].hora_ms < .[$i - 1].hora_ms)] | length' "$DIR/linha-do-tempo.json")"
  echo "eventos cuja hora física é menor que a do anterior na ordem de lamport: $fora" | tee -a "$DIR/resultado.txt"
}

case "${1:-}" in
  rajada) exigir_cluster; shift; rajada "$@";;
  parar)  exigir_cluster; parar;;
  atraso) exigir_cluster; shift; atraso "$@";;
  -h|--help) uso;;
  *) uso; exit 1;;
esac
