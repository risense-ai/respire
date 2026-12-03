# Run from the repository root. Component build manifests stay independent.
ifeq ($(wildcard AGENTS.md),)
$(error Run make from the Respire repository root: AGENTS.md is missing)
endif
ifeq ($(wildcard apps/runtime/Cargo.toml),)
$(error Run make from the Respire repository root: apps/runtime/Cargo.toml is missing)
endif

.DEFAULT_GOAL := check
.PHONY: setup check test-core test-runtime test-cli test-client2 test-ui dev clean

LINUX_TAGS := production,gtk3
CLIENT2_TAGS = $(if $(filter linux,$(shell go env GOOS)),$(LINUX_TAGS),production)

setup:
	node scripts/setup.mjs

check:
	node scripts/check-guardrails.mjs
	node scripts/check-docs.mjs
	node scripts/check-feature-inventory.mjs
	node --test scripts/check-docs.test.mjs scripts/check-feature-inventory.test.mjs scripts/bump-version.test.mjs

test-core:
	cargo test --locked --manifest-path apps/core/Cargo.toml

test-runtime:
	cargo test --locked --manifest-path apps/runtime/Cargo.toml --workspace --lib --tests --bins

test-cli:
	cd apps/cli && cargo test --locked --workspace

test-client2:
	go -C packages/runtime-sdk-go generate ./...
	go -C apps/client2 test -tags $(CLIENT2_TAGS) ./...

test-ui:
	node apps/client2/scripts/run-frontend-ci.mjs

dev:
	cargo run --locked --manifest-path apps/runtime/Cargo.toml -p respire_runtime --bin rsrs-runtime

clean:
	cargo clean --manifest-path apps/core/Cargo.toml
	cargo clean --manifest-path apps/runtime/Cargo.toml
	cargo clean --manifest-path apps/cli/Cargo.toml
