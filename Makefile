.DEFAULT_GOAL := help
.PHONY: help up down ps logs test lint verificar demo rajada parar atraso clean

help: ## lista os comandos
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  make %-10s %s\n", $$1, $$2}'

up: ## constrói e sobe o cluster, esperando ficar saudável
	docker compose up -d --build --wait

down: ## derruba o cluster
	docker compose down --remove-orphans

ps: ## estado dos contêineres
	docker compose ps

logs: ## acompanha os logs dos nós e do nginx
	docker compose logs -f --tail 50

test: ## testes de unidade e integração do nó
	cd rust-app && cargo test --locked

lint: ## fmt, clippy e shellcheck
	cd rust-app && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings
	shellcheck -x scripts/*.sh

verificar: ## teste de fumaça com o cluster no ar
	scripts/verificar.sh

demo: ## demonstração com cadeia causal e eventos concorrentes
	scripts/demo.sh

rajada: ## experimento 1: mensagens simultâneas
	scripts/experimento.sh rajada

parar: ## experimento 2: para e religa um nó
	scripts/experimento.sh parar

atraso: ## experimento 3: atraso de rede com tc netem
	scripts/experimento.sh atraso

clean: ## remove contêineres, rede, imagem local e evidências geradas
	docker compose down -v --remove-orphans --rmi local
	find evidencias -mindepth 1 ! -name .gitkeep -exec rm -rf {} +
