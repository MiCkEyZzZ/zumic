# Quick Start

## Requirements

- Rust toolchain (`rustup` + `cargo`)
- Git

## Installation

```zsh
git clone https://github.com/MiCkEyZzZ/zumic
cd zumic
cargo build
```

## Starting the Server

Zumic supports three storage modes:

```zsh
# In-memory (data lost on restart)
ZUMIC_MODE=memory cargo run --bin zumic

# Persistent (data saved to zumic.aof)
ZUMIC_MODE=persistent cargo run --bin zumic

# Cluster (work in progress)
ZUMIC_MODE=cluster cargo run --bin zumic
```

Default address: `127.0.0.1:6174`

## First Commands

### Via CLI

```zsh
# Set a value
cargo run --bin zumic-cli -- SET hello world
OK

# Get a value
cargo run --bin zumic-cli -- GET hello
world

# Delete a key
cargo run --bin zumic-cli -- DEL hello
1

# Ping the server
cargo run --bin zumic-cli -- PING
PONG
```

### Via nc (raw wire)

```zsh
$ nc 127.0.0.1 6174
PING
+PONG
SET hello world
+OK
GET hello
+world
DEL hello
:1
```

## Output Formats

The CLI supports three output formats:

| Flag              | Description              | Example                |
| ----------------- | ------------------------ | ---------------------- |
| `--output pretty` | Human-readable (default) | `OK`, `world`, `1`     |
| `--output raw`    | Wire-level ZSP frames    | `+OK`, `+world`, `:1`  |
| `--output json`   | JSON-encoded values      | `"OK"`, `"world"`, `1` |

```zsh
cargo run --bin zumic-cli -- --output json GET hello
"world"

cargo run --bin zumic-cli -- --output raw GET hello
+world
```

## Storage Modes

| Mode         | Persistence | File        | Data survives restart |
| ------------ | ----------- | ----------- | --------------------- |
| `memory`     | No          | —           | No                    |
| `persistent` | Yes         | `zumic.aof` | Yes                   |
| `cluster`    | WIP         | TBD         | WIP                   |

## Next Steps

- See [COMMANDS.md](./COMMANDS.md) for the full command reference.
