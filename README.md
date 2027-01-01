# Zumic

> ⚠️ Project Status: Active development. Experimental project. Not yet production-ready
(except for basic persistent mode).

Zumic is an in-memory data store with persistence support, written in Rust. Designed
for modern workloads with extensibility and observability.

## Quick Start

```zsh
# Clone
git clone https://github.com/MiCkEyZzZ/zumic
cd zumic

# Build
cargo build

# Run server (memory / persistent / cluster)
ZUMIC_MODE=memory cargo run --bin zumic
ZUMIC_MODE=persistent cargo run --bin zumic
ZUMIC_MODE=cluster cargo run --bin zumic
```

### Storage Modes

| Mode         | Persistence | File Created | Data Survives Restart |
| ------------ | ----------- | ------------ | --------------------- |
| `memory`     | ❌ No        | None         | ❌ No                 |
| `persistent` | ✅ Yes       | `zumic.aof`  | ✅ Yes                |
| `cluster`    | 🚧 WIP      | TBD          | 🚧 WIP                |

**Memory mode**: All data stored in RAM only. Fast, but data is lost on restart.
**Persistent mode**: Data is written to `zumic.aof` file. After server restart,
all data is restored automatically.
**Cluster mode**: Distributed mode (work in progress).

## Runtime Configuration

Zumic reads configuration from `src/config/default.toml`, then an optional profile
`src/config/<ZUMIC_MODE>.toml`, then `ZUMIC_*` environment variables.

| Variable              | Default (local)     | Notes                                                                                          |
| --------------------- | ------------------- | ---------------------------------------------------------------------------------------------- |
| `ZUMIC_MODE`          | `dev`               | Config profile name (`memory`/`persistent`/`cluster`/`dev`); selects `src/config/<mode>.toml`. |
| `ZUMIC_STORAGE_TYPE`  | `memory`            | Storage engine: `memory`, `persistent`, `cluster`.                                             |
| `ZUMIC_LISTEN_ADDRESS`| `127.0.0.1:6174`    | Bind address. Use `0.0.0.0:6174` inside containers.                                            |
| `ZUMIC_AOF_PATH`      | `zumic.aof`         | AOF file path (used in `persistent` mode).                                                     |

For nested config keys use `__` (for example, `ZUMIC_PERSISTENT_STORE__SYNC_POLICY=Always`).
See `.env.example` for a starter set.

## Run with Docker (dev preview)

> Experimental local preview. Not production-ready. Cluster mode is WIP.

Run from GHCR (memory mode):

```zsh
docker run --rm -p 6174:6174 ghcr.io/mickeyzzz/zumic:<tag>
```

Persistent run with a named volume (recommended):

```zsh
docker run --rm -p 6174:6174 \
  -e ZUMIC_STORAGE_TYPE=persistent \
  -e ZUMIC_LISTEN_ADDRESS=0.0.0.0:6174 \
  -e ZUMIC_AOF_PATH=/data/zumic.aof \
  -v zumic_data:/data \
  ghcr.io/mickeyzzz/zumic:<tag>
```

Docker Compose (persistent, named volume by default):

```zsh
docker compose up -d --build
```

**Localhost vs container:** by default Zumic listens on `127.0.0.1:6174` for
local non-Docker runs. Inside a container `127.0.0.1` is reachable only from the
container itself, so published ports (`-p 6174:6174`) would not connect. The
container image/compose sets `ZUMIC_LISTEN_ADDRESS=0.0.0.0:6174` and Docker maps
the host port to the container port.

`docker-compose.yml` uses a named volume (`zumic_data:/data`) by default because
bind mounts may be created as `root:root` while the container runs as non-root
uid `10001`. If you prefer a host bind mount, use `./data:/data` and prepare it:

```zsh
mkdir -p data
sudo chown 10001:10001 data
```

For local image builds, you can also use:

```zsh
docker build -t zumic:local .
docker run --rm -p 6174:6174 zumic:local
```

Convenience recipes are available in `justfile`: `just docker-build`,
`just docker-run`, `just docker-compose-up`, `just docker-compose-down`,
`just docker-smoke`.

## Protocol vs CLI output — short explanation

There are two common ways to interact with Zumic:

- **Wire(raw)** — the exact bytes exchanged on the network ZSP. Tools like `nc`
  show raw frames including protocol prefixes (`+`, `:`, `,`, `$`, `*`, etc.). Use
  this for protocol debugging and tests.
- **CLI(pretty)** — the Zumic client parses protocol frames and prints the _semantic_
  value only (no protocol prefixes). This is human-friendly and is the CLI default.
- **JSON** — is a machine-readable output, convenient for scripts and CI.

> Note: `zumic-cli --output raw` prints a CLI-formatted frame string. It may differ
> from the exact bytes shown by `nc` (for example, bulk strings appear as `$3\r\nbar\r\n`
> on the wire, while current CLI raw may print `+bar`).

Mapping examples:

| Wire (ZSP)      | CLI (pretty)                                         |
| --------------- | ---------------------------------------------------- |
| `+OK`           | `OK`                                                 |
| `$3\r\nbar\r\n` | `bar`                                                |
| `:1`            | `1`                                                  |
| `$-1`           | `(nil)`                                              |
| `*3` / bulks    | printed as list or one-per-line depending on command |

## Example Usage

### Starting the Server

```zsh
ZUMIC_MODE=memory cargo run --bin zumic
```

**Output:**

```zsh
    Zumic 0.6.0 (64-bit)
    ----------------------------------------------
    Mode:             debug
    Listening:        127.0.0.1:6174
    Port:             6174
    Storage:          in-memory
    PID:              184167
    Host:             ******-****-***
    OS/Arch:          linux/x86_64
    CPU(s):           *
    Memory:           *****.* GB
    Git:              961da97
    Build:            961da97 (07.10.2025 08:25:17)

2026-12-05T09:31:05.131850Z  INFO zumic: Initializing in-memory storage
[97268] 05 Dec 2026 10:31:05.132 # Server initialized
[97268] 05 Dec 2026 10:31:05.132 # Server started, Zumic version 0.6.0
[97268] 05 Dec 2026 10:31:05.132 * Ready to accept connections
```

### Raw wire interaction (via `nc`)

```bash
$ nc 127.0.0.1 6174
SET foo bar
+OK
GET foo
$3
bar
DEL foo
:1
```

### CLI — pretty (default)

```bash
# by default zumic-cli prints parsed, human-friendly values
$ cargo run -p zumic-cli -- SET foo bar
OK

$ cargo run -p zumic-cli -- GET foo
bar

$ cargo run -p zumic-cli -- DEL foo
1
```

### CLI — raw (show protocol frames)

```bash
# instruct CLI to output raw protocol frames (CLI formatter output)
$ cargo run -p zumic-cli -- --output raw -- GET foo
+bar
```

### CLI — json (machine-readable)

```bash
# JSON output for integration / scripts
$ cargo run -p zumic-cli -- --output json -- GET foo
"bar"
```

## Using the CLI

`zumic-cli` supports subcommands and flags. Important option:

- `--output <pretty|raw|json>` — controls how responses are printed.
  - `pretty` — default, human readable.
  - `raw` — prints wire-level frames.
  - `json` — prints JSON-encoded semantic values.

Examples:

```bash
cargo run -p zumic-cli -- --output pretty GET mykey
cargo run -p zumic-cli -- --output raw    GET mykey
cargo run -p zumic-cli -- --output json   GET mykey
```

## Architecture Idea

```text
                        ┌─────────────────────────┐
                        │        CLIENTS          │
                        │ CLI • SDK • Tools       │
                        │ REST • Pub/Sub          │
                        └───────────┬─────────────┘
                                    │  ZSP frames
                                    ▼
                        ┌─────────────────────────┐
                        │        ZSP LAYER        │
                        │ RESP-like protocol      │
                        │ parser / serializer     │
                        └─────────────┬───────────┘
                                      │ commands
                                      ▼
                  ┌─────────────────────────────────────────┐
                  │                ENGINE                   │
                  │  In-Memory Data Structures:             │
                  │  hash • list • set • zset • bitmap      │
                  │  geo • smart types                      │
                  └─────────┬──────────────────────┬────────┘
                            │                      │
                            │                      │
                            │                      │
                            ▼                      ▼
                    ┌────────────────┐   ┌─────────────────────────┐
                    │   SNAPSHOT     │   │     AOF LOG             │
                    │   ZDB format   │   │  append-only operations │
                    │  streaming I/O │   │  fsync policy           │
                    │   CRC checks   │   │  replay on restore      │
                    └───────┬────────┘   └──────────┬──────────────┘
                            │                       │
        restore(path):      │     load snapshot     │   replay ops
                            └───────────┬───────────┘
                                        ▼
                             ┌──────────────────────┐
                             │      RESTORE         │
                             │  ZDB → AOF → Engine  │
                             └──────────┬───────────┘
                                        │
                                        ▼
                        ┌───────────────────────────────────┐
                        │              CLUSTER              │
                        │ Replication • Sharding • Failover │
                        │ Replica stream from Engine        │
                        └───────────────────────────────────┘
```

## Troubleshooting

- If `nc` output differs from `zumic-cli` output, that is expected: `nc` shows protocol
  frames; `zumic-cli` prints parsed values.
- If you need protocol-level debugging, use `nc` or `--output raw`.
- To integrate Zumic into scripts, prefer `--output json` for deterministic parsing.

## Contributing

See. [CONTRIBUTING.md](CONTRIBUTING.md). Follow tests and linting rules before submitting
PRs.

## License

Licensed under either:

- [Apache License, Version 2.0](LICENSE.APACHE)
- [MIT License](LICENSE.MIT)
