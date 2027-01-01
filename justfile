# Zumic development recipes (just)

set shell := ["bash", "-euo", "pipefail", "-c"]

build_target := `test -f .cargo/config.toml && grep -E '^\s*target\s*=' .cargo/config.toml | head -1 | cut -d'"' -f2 || true`
target_arg := if build_target != "" { "--target " + build_target } else { "" }
target_dir := "target/" + if build_target != "" { build_target + "/" } else { "" }
version := "v" + `awk -F'"' '/^version/ {print $2}' Cargo.toml`

default:
    @just --list

# @help Build
[group('build')]
build:
    cargo build {{ target_arg }}

[group('build')]
build-release:
    cargo build --release {{ target_arg }}

[group('build')]
build-all-platforms:
    @echo "Building for multiple platforms..."
    cargo build --release --target x86_64-unknown-linux-gnu
    cargo build --release --target aarch64-unknown-linux-gnu
    cargo build --release --target x86_64-apple-darwin
    cargo build --release --target x86_64-pc-windows-msvc

# @help Test
[group('test')]
check:
    cargo check

[group('test')]
clippy:
    cargo clippy -- -D warnings

[group('test')]
clippy-ci:
    cargo clippy --all-targets --all-features -- -D warnings

[group('test')]
nextest:
    cargo nextest run

[group('test')]
test:
    cargo test

[group('test')]
test-ci:
    cargo fmt -- --check
    just clippy-ci
    just test-all

[group('test')]
miri:
    cargo miri test

[group('test')]
miri-test TEST:
    cargo miri test {{ TEST }}

# @help Format & Lints
[group('format')]
fmt:
    cargo fmt --all

[group('format')]
fmt-toml:
    taplo format

[group('format')]
fmt-all:
    just fmt
    just fmt-toml

[group('format')]
check-toml:
    taplo format --check

[group('format')]
check-all:
    just check
    just clippy
    just fmt
    just check-toml

# @help Bench & Fuzz
[group('bench-fuzz')]
bench:
    cargo bench

[group('bench-fuzz')]
fuzz:
    ./scripts/run_fuzz.sh decode_value 2

[group('bench-fuzz')]
fuzz-target TARGET MINUTES="10":
    ./scripts/run_fuzz.sh {{ TARGET }} {{ MINUTES }}

[group('bench-fuzz')]
fuzz-long:
    ./scripts/run_fuzz.sh decode_value 60

[group('bench-fuzz')]
fuzz-quick:
    ./scripts/run_fuzz.sh decode_value 1

[group('bench-fuzz')]
fuzz-decode:
    ./scripts/run_fuzz.sh decode_value 10

[group('bench-fuzz')]
fuzz-build:
    cd fuzz && cargo +nightly fuzz build decode_value

[group('bench-fuzz')]
fuzz-clean:
    rm -rf fuzz/artifacts/* fuzz/corpus/* results/*

# @help Misc
[group('misc')]
clean:
    cargo clean

[group('misc')]
clean-all:
    cargo clean
    just fuzz-clean

# @help Git
[group('git')]
git-add:
    git add .

[group('git')]
git-commit MSG:
    git commit -m "{{ MSG }}"

[group('git')]
git-push:
    git push

[group('git')]
git-status:
    git status

# @help Git Release
[group('release')]
git-tag VERSION:
    git tag -a {{ VERSION }} -m "Release {{ VERSION }}"

[group('release')]
git-push-tag VERSION:
    git push origin {{ VERSION }}

[group('release')]
prepare-release VERSION:
    #!/usr/bin/env bash
    if [ -f scripts/prepare-release.sh ]; then
      ./scripts/prepare-release.sh {{ VERSION }}
    else
      echo "Error: scripts/prepare-release.sh not found"
      exit 1
    fi

[group('release')]
git-release VERSION:
    just git-tag {{ VERSION }}
    just git-push-tag {{ VERSION }}
    @echo "✅ Tag {{ VERSION }} pushed. GitHub Actions will create the release automatically."
    @echo "Monitor: https://github.com/MiCkEyZzZ/zumic/actions"

[group('release')]
release-auto:
    just git-release {{ version }}

[group('release')]
bump-version:
    cargo set-version --bump patch
    git add Cargo.toml Cargo.lock
    git commit -m "chore: bump version to $(awk -F'"' '/^version/ {print $2}' Cargo.toml)"

[group('release')]
release-all:
    #!/usr/bin/env bash
    read -r -p "Version (e.g., v0.5.0): " ver
    just prepare-release "${ver}"
    just test-ci
    echo "Tests passed. Ready to commit and push."
    read -r -p "Continue with git commit and tag? [y/N] " confirm
    if [ "${confirm}" = "y" ]; then
      git add -A
      git commit -m "chore: prepare release ${ver}"
      just git-release "${ver}"
    fi

# @help Property testing
[group('property')]
proptest-quick:
    PROPTEST_CASES=100 cargo test --test property_tests
    PROPTEST_CASES=100 cargo test --test hll_property_tests
    PROPTEST_CASES=100 cargo test --test skiplist_property_tests

[group('property')]
proptest:
    cargo test --test property_tests
    cargo test --test hll_property_tests
    cargo test --test skiplist_property_tests

[group('property')]
proptest-long:
    PROPTEST_CASES=10000 cargo test --test property_tests
    PROPTEST_CASES=10000 cargo test --test hll_property_tests
    PROPTEST_CASES=10000 cargo test --test skiplist_property_tests

[group('property')]
proptest-verbose:
    PROPTEST_CASES=1000 RUST_LOG=debug cargo test --test property_tests -- --nocapture
    PROPTEST_CASES=1000 RUST_LOG=debug cargo test --test hll_property_tests -- --nocapture
    PROPTEST_CASES=1000 RUST_LOG=debug cargo test --test skiplist_property_tests -- --nocapture

[group('property')]
proptest-zdb:
    cargo test --test property_tests

[group('property')]
proptest-hll:
    cargo test --test hll_property_tests

[group('property')]
proptest-skiplist:
    cargo test --test skiplist_property_tests

[group('property')]
proptest-hll-quick:
    PROPTEST_CASES=100 cargo test --test hll_property_tests

[group('property')]
proptest-skiplist-quick:
    PROPTEST_CASES=100 cargo test --test skiplist_property_tests

[group('property')]
proptest-skiplist-long:
    PROPTEST_CASES=10000 cargo test --test skiplist_property_tests

[group('property')]
proptest-hll-long:
    PROPTEST_CASES=10000 cargo test --test hll_property_tests

[group('property')]
proptest-hll-verbose:
    PROPTEST_CASES=1000 RUST_LOG=debug cargo test --test hll_property_tests -- --nocapture

[group('property')]
proptest-skiplist-verbose:
    PROPTEST_CASES=1000 RUST_LOG=debug cargo test --test skiplist_property_tests -- --nocapture

[group('property')]
proptest-all:
    just proptest-zdb
    just proptest-hll
    just proptest-skiplist

[group('property')]
proptest-coverage:
    cargo tarpaulin --tests --out Html --output-dir coverage/ --test property_tests --test hll_property_tests --test skiplist_property_tests

[group('property')]
proptest-continuous:
    #!/usr/bin/env bash
    while true; do
      echo "Running property tests iteration $(date)"
      PROPTEST_CASES=1000 cargo test --test property_tests || break
      PROPTEST_CASES=1000 cargo test --test hll_property_tests || break
      PROPTEST_CASES=1000 cargo test --test skiplist_property_tests || break
      sleep 60
    done

[group('property')]
proptest-timing:
    @echo "==> ZDB property tests timing:"
    time PROPTEST_CASES=1000 cargo test --test property_tests
    @echo "==> HLL property tests timing:"
    time PROPTEST_CASES=1000 cargo test --test hll_property_tests
    @echo "==> SkipList property tests timing:"
    time PROPTEST_CASES=1000 cargo test --test skiplist_property_tests

[group('property')]
stress-test:
    PROPTEST_CASES=10000 cargo test --test stress_tests

[group('property')]
stress-test-quick:
    PROPTEST_CASES=1000 cargo test --test stress_tests

[group('property')]
endurance-test:
    cargo test --test stress_tests test_endurance_many_iterations --release -- --ignored --nocapture

[group('property')]
test-all:
    @echo "==> Running unit tests..."
    cargo test --lib
    @echo "==> Running integration tests..."
    cargo test --test hll_integration_tests
    @echo "==> Running property tests (ZDB)..."
    just proptest-zdb
    @echo "==> Running property tests (HLL)..."
    just proptest-hll
    @echo "==> Running property tests (SkipList)..."
    just proptest-skiplist
    @echo "==> Running stress tests (quick)..."
    just stress-test-quick
    @echo "✅ All tests passed!"

[group('property')]
find-bugs-fast:
    PROPTEST_CASES=500 cargo test --test property_tests roundtrip_all_values
    PROPTEST_CASES=500 cargo test --test property_tests numeric_edge_cases
    PROPTEST_CASES=500 cargo test --test hll_property_tests add_idempotence
    PROPTEST_CASES=500 cargo test --test hll_property_tests merge_commutativity
    cargo test --test stress_tests test_compression_pathological_cases

# @help Run
[group('run')]
run:
    cargo run

[group('run')]
run-full:
    ZUMIC_BANNER=full cargo run

[group('run')]
run-compact:
    ZUMIC_BANNER=compact cargo run

[group('run')]
run-release:
    cargo build --release {{ target_arg }}
    ./{{ target_dir }}release/zumic

[group('run')]
run-m:
    RUST_ENV=memory cargo run --bin zumic

[group('run')]
run-p:
    RUST_ENV=persistent cargo run --bin zumic

[group('run')]
run-c:
    RUST_ENV=cluster cargo run --bin zumic

# @help CI/CD
[group('ci')]
ci-local:
    @echo "==> Running CI checks locally..."
    @echo "==> 1. Format check"
    cargo fmt -- --check
    @echo "==> 2. Clippy"
    just clippy-ci
    @echo "==> 3. Tests"
    cargo test
    @echo "==> 4. Property tests (quick)"
    just proptest-quick
    @echo "✅ All CI checks passed!"

[group('ci')]
simulate-ci:
    @echo "==> Simulating full CI pipeline..."
    just ci-local
    @echo "==> Building release"
    just build-release
    @echo "==> Fuzz test (quick)"
    just fuzz-quick
    @echo "✅ CI simulation complete!"

[group('help')]
help:
    @echo "Zumic justfile (version {{ version }})"
    @echo "Usage: just <recipe>"
    @echo
    @just --list --list-prefix "  "

# @help Docker
[group('docker')]
docker-build:
    docker build -t zumic:local .

[group('docker')]
docker-run:
    docker run --rm --name zumic -p 6174:6174 zumic:local

[group('docker')]
docker-compose-up:
    docker compose up -d --build

[group('docker')]
docker-compose-down:
    docker compose down

[group('docker')]
docker-smoke:
    #!/usr/bin/env bash
    set -euo pipefail
    name="zumic-smoke-$$"
    port="${ZUMIC_SMOKE_PORT:-16174}"
    image="${ZUMIC_DOCKER_IMAGE:-zumic:local}"

    cleanup() {
      docker rm -f "$name" >/dev/null 2>&1 || true
    }
    trap cleanup EXIT

    docker build -t "$image" .
    docker run -d --rm --name "$name" -e ZUMIC_LOG_LEVEL=warn -p "${port}:6174" "$image" >/dev/null

    # Wait for TCP port.
    for _ in $(seq 1 30); do
      if (echo >"/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
        break
      fi
      sleep 0.2
    done

    if ! (echo >"/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
      echo "smoke failed: server did not start on port ${port}" >&2
      docker logs "$name" || true
      exit 1
    fi

    # Use python3 for a portable TCP smoke check (nc variants differ on EOF behavior).
    reply="$(SMOKE_PORT="$port" python3 -c $'import os,socket,time\nport=int(os.environ["SMOKE_PORT"])\ns=socket.create_connection(("127.0.0.1",port),2)\ns.settimeout(2)\nreply=b""\nfor cmd in (b"SET smoke ok\\r\\n", b"GET smoke\\r\\n", b"DEL smoke\\r\\n"):\n    s.sendall(cmd)\n    time.sleep(0.05)\ndeadline=time.time()+2\nwhile time.time()<deadline and reply.count(b"\\n")<3:\n    try:\n        chunk=s.recv(4096)\n    except socket.timeout:\n        break\n    if not chunk:\n        break\n    reply+=chunk\ns.close()\nprint(reply.decode("utf-8", errors="replace"), end="")')"
    printf '%s\n' "$reply"

    echo "docker smoke ok"
