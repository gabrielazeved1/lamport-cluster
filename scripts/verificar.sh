#!/usr/bin/env bash
. "$(dirname "$0")/lib.sh"
USO="  scripts/verificar.sh    teste de fumaça do cluster no ar (usado na ci)"
case "${1:-}" in -h|--help) uso; exit 0;; esac

exigir_cluster
falhas=0
checa() { if [ "$2" = "$3" ]; then ok "$1"; else warn "$1: esperado '$3', obtido '$2'"; falhas=$((falhas + 1)); fi; }

titulo "contrato"
for n in $NOS; do
  checa "GET /no/$n/health" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/no/$n/health")" "200"
  checa "GET /no/$n/estado chega ao nó $n" "$(api GET "/no/$n/estado" | jq -r .no)" "$n"
done

titulo "round-robin"
vistos="$(for _ in 1 2 3 4 5 6; do api GET /estado | jq -r .no; done | sort -u | tr '\n' ' ')"
checa "6 chamadas a /estado passam pelos 3 nós" "$vistos" "1 2 3 "

titulo "rede interna protegida"
checa "POST /interno/mensagem bloqueado" "$(curl -s -o /dev/null -w '%{http_code}' -X POST "$BASE/interno/mensagem")" "403"
checa "POST /no/1/interno/mensagem bloqueado" "$(curl -s -o /dev/null -w '%{http_code}' -X POST "$BASE/no/1/interno/mensagem")" "403"

titulo "regras do relógio"
l1="$(relogio 1)"; l2="$(relogio 2)"
checa "evento local soma 1" "$(evento 1 fumaca | jq -r .relogio)" "$((l1 + 1))"
resp="$(enviar 1 2 fumaca)"
envio="$(echo "$resp" | jq -r .envio.relogio)"
esperado=$(( (l2 > envio ? l2 : envio) + 1 ))
checa "envio soma 1" "$envio" "$((l1 + 2))"
checa "recebimento faz max(local, msg) + 1" "$(echo "$resp" | jq -r .recebimento.relogio)" "$esperado"

echo
[ "$falhas" -eq 0 ] || die "$falhas verificação(ões) falharam"
ok "tudo certo"
