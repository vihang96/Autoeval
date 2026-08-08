.DEFAULT_GOAL := help
.PHONY: help demo validate eval check test build lint fmt fix run clean deps ci

## help: list available targets
help:
	@grep -E '^## ' $(MAKEFILE_LIST) | sed 's/## /  make /' | column -t -s ':'

## demo: run the current milestone checkpoint — see docs/CHECKPOINTS.md
demo:
	@cargo run -q -p autoeval-core --example report

## validate: check the bundled example datasets and judges
validate:
	@cargo run -q -p autoeval-cli -- validate \
		--dataset examples/support/dataset.jsonl --judge examples/support/judge.toml
	@cargo run -q -p autoeval-cli -- validate \
		--dataset examples/agent/dataset.jsonl --judge examples/agent/judge.toml

## eval: the full loop end to end, offline — run, import labels, report
eval:
	@rm -f autoeval.db
	@cargo run -q -p autoeval-cli -- run examples/support/judge.toml \
		--dataset examples/support/dataset.jsonl --provider synthetic
	@echo
	@cargo run -q -p autoeval-cli -- annotate import examples/support/annotations.jsonl \
		--judge examples/support/judge.toml --raters examples/support/raters.jsonl
	@cargo run -q -p autoeval-cli -- align --judge examples/support/judge.toml

## check: the full gate — fmt, lint, test. Run this before committing
check: fmt lint test
	@echo "\033[32mall checks passed\033[0m"

## test: run all tests
test:
	@cargo test --workspace

## build: build the workspace
build:
	@cargo build --workspace

## lint: clippy with warnings denied
lint:
	@cargo clippy --workspace --all-targets -- -D warnings

## fmt: check formatting (does not modify)
fmt:
	@cargo fmt --all --check

## fix: apply formatting and machine-applicable clippy fixes
fix:
	@cargo fmt --all
	@cargo clippy --workspace --all-targets --fix --allow-dirty --allow-staged

## run: run the CLI — make run ARGS="align --judge foo"
run:
	@cargo run -q -p autoeval-cli -- $(ARGS)

## deps: find unused dependencies
deps:
	@cargo machete || echo "cargo-machete not installed: cargo install cargo-machete"

## ci: what CI runs — check plus a release build
ci: check
	@cargo build --release --workspace

## clean: remove build artifacts
clean:
	@cargo clean
