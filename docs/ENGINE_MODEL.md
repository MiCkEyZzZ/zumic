# Engine Model

This document describes the internal architecture of Zumic: how a client request
travels through the system, how data is stored, and how persistence works.

## Overview

Zumic is structured as a layered system. Each layer has a single responsibility
and communicates only with adjacent layers.

```text
┌─────────────────────────────────────┐
│         Client (CLI / nc / SDK)     │
├─────────────────────────────────────┤
│         ZSP Protocol Layer          │
│  frame encode/decode (ZspFrame)     │
│  network/zsp/frame/                 │
├─────────────────────────────────────┤
│         Command Pipeline            │
│  parse_command() → StoreCommand     │
│  execute_store_command()            │
│  network/connection.rs              │
│  network/zsp/protocol/parser.rs     │
├─────────────────────────────────────┤
│         StorageEngine               │
│  dispatches to concrete backend     │
│  engine/storage.rs                  │
├─────────────────────────────────────┤
│  Memory  │  Persistent  │  Cluster  │
│  (RAM)   │  (AOF+shards)│  (WIP)    │
│  engine/memory.rs                   │
│  engine/persistent.rs               │
│  engine/cluster.rs                  │
├─────────────────────────────────────┤
│         ZDB Persistence Layer       │
│  binary serialization to disk       │
│  engine/zdb/                        │
└─────────────────────────────────────┘
```

## Request Lifecycle

A command from the client goes through the following stages regardless of whether
it arrives via CLI (ZSP binary) or nc (plain text):

```text
1. TCP bytes arrive at ConnectionHandler
        │
2. process_buffer() detects protocol:
   ├── plain text  → text_to_zsp_frame()   ─┐
   └── ZSP frame   → ZspDecoder            ─┤
                                            │
3. ZspFrame::Array(["SET", "key", "val"]) ◄─┘
        │
4. parse_command()                    [parser.rs]
   ZspFrame → ZSPCommand → StoreCommand
        │
5. execute_store_command()            [connection.rs]
   StoreCommand → StorageEngine method
        │
6. StorageEngine dispatches to backend
   (Memory / Persistent / Cluster)
        │
7. Result → ZspFrame → ZspEncoder → TCP bytes → client
```

The key design decision: both plain text and ZSP go through the same pipeline from
step 3 onward. There is no separate text-protocol handler.

## ZSP Protocol

ZSP (Zumic Serialization Protocol) is a RESP3-compatible binary protocol with extensions.

Each frame starts with a single-byte type prefix:

| Prefix | Type             | Example                  |
| ------ | ---------------- | ------------------------ |
| `+`    | Simple String    | `+OK\r\n`                |
| `-`    | Error            | `-ERR unknown\r\n`       |
| `:`    | Integer          | `:42\r\n`                |
| `,`    | Float (Double)   | `,3.14\r\n`              |
| `#`    | Boolean          | `#t\r\n`                 |
| `$`    | Bulk String      | `$5\r\nhello\r\n`        |
| `_`    | Null             | `_\r\n`                  |
| `*`    | Array            | `*2\r\n+a\r\n+b\r\n`     |
| `%`    | Map (Dictionary) | `%1\r\n+key\r\n+val\r\n` |
| `~`    | Set              | `~2\r\n+a\r\n+b\r\n`     |
| `>`    | Push (pub/sub)   | `>3\r\n...`              |
| `^`    | ZSet (extension) | `^1\r\n+m\r\n,1.5\r\n`   |

ZSP extends RESP3 with the `^` ZSet frame type for sorted sets.

## Command Pipeline

Command are represented at three levels:

```text
ZSPCommand          (network/zsp/protocol/command.rs)
  ↓ into_executable()
StoreCommand        (command/execute.rs)
  ↓ execute_store_command()
StorageEngine call  (engine/storage.rs)
```

ZSPCommand - wire-level representation, mirrors what arrives over the network.
Lives only in the ZSP layer.
