# One-word commands for the whole project. Run them from this folder.
#   core/     Rust security core (keys, identities, voting codes, ballots, PBFT, chain)
#   gateway/  Go web gateway (HTTP API, admin login, panels); starts the core itself
#   frontend/ React + TypeScript panels
STATION = TSBT_DATA_DIR=data TSBT_BIND=127.0.0.1:8080 TSBT_CORE_BIN=target/release/tsbt-core
GOBIN := $(shell go env GOPATH)/bin

.PHONY: setup proto build run dev test bench clean

setup:            ## install frontend packages and Go modules (once)
	npm --prefix frontend install
	cd gateway && go mod download

proto:            ## regenerate the Go gRPC code after editing proto/ (Rust regenerates on build)
	PATH="$$PATH:$(GOBIN)" protoc -I proto --go_out=gateway/internal/gen --go_opt=module=tsbtchain/gateway/internal/gen \
	  --go-grpc_out=gateway/internal/gen --go-grpc_opt=module=tsbtchain/gateway/internal/gen tsbt/v1/core.proto

build:            ## build the panels, the Rust core and the Go gateway
	npm --prefix frontend run build
	cargo build --release
	cd gateway && go build -o ../target/tsbt-gateway ./cmd/tsbt-gateway

run: build        ## start the station: voter booth on :8080/, admin on :8080/admin
	$(STATION) target/tsbt-gateway

dev:              ## live-reload the panels on :5173 (start `make run` in another terminal first)
	npm --prefix frontend run dev

test:             ## Rust tests, Go tests (incl. one against the real core), TypeScript check
	cargo test --release
	cd gateway && go vet ./... && go test ./...
	npm --prefix frontend run typecheck

bench:            ## timing measurements: Rust core alone, then end to end through Go + gRPC
	cargo test --release --test bench -- --ignored --nocapture --test-threads=1
	cd gateway && go test -run '^$$' -bench 'Vote|List' -benchtime 3000x ./internal/api
	cd gateway && go test -run '^$$' -bench 'Seal' -benchtime 20x ./internal/api

clean:
	cargo clean
	rm -rf frontend/dist target/tsbt-gateway
