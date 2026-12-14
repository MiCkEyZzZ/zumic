# Commands Reference

Each command is shown in three forms:

- **nc** — raw wire interaction (ZSP protocol frames as-is)
- **CLI pretty** — parsed human-readable output (default)
- **CLI raw / json** — CLI output format (`raw` = CLI-formatted frame string,
  `json` = JSON value)

> Status note: this doc mixes currently exposed commands and command examples.
> Set/Geo sections are kept as-is for now (not part of the current cleanup slice).

---

## String / Key-Value

### SET

```zsh
# nc
SET foo bar
+OK

# CLI
cargo run --bin zumic-cli -- SET foo bar
OK

# CLI raw
cargo run --bin zumic-cli -- --output raw SET foo bar
+OK

# CLI json
cargo run --bin zumic-cli -- --output json SET foo bar
"OK"
```

### GET

```zsh
# nc (raw wire)
GET foo
$3
bar

GET missing
$-1

# CLI
cargo run --bin zumic-cli -- GET foo
bar

cargo run --bin zumic-cli -- GET missing
(nil)

# CLI raw (CLI formatter output)
cargo run --bin zumic-cli -- --output raw GET foo
+bar

# CLI json
cargo run --bin zumic-cli -- --output json GET foo
"bar"
```

### DEL

```zsh
# nc
DEL foo
:1

DEL missing
:0

# CLI
cargo run --bin zumic-cli -- DEL foo
1

# CLI raw
cargo run --bin zumic-cli -- --output raw DEL foo
:1
```

### MSET

```zsh
# nc
MSET k1 v1 k2 v2 k3 v3
+OK

# CLI
cargo run --bin zumic-cli -- MSET k1 v1 k2 v2
OK
```

### MGET

```zsh
# nc
MGET k1 k2 missing
*3
$2
v1
$2
v2
$-1

# CLI
cargo run --bin zumic-cli -- MGET k1 k2 missing
v1
v2
(nil)
```

### RENAME

```zsh
# nc
SET oldkey value
+OK
RENAME oldkey newkey
+OK
GET newkey
+value

# CLI
cargo run --bin zumic-cli -- RENAME oldkey newkey
OK
```

### RENAMENX

```zsh
# nc — renames only if newkey does not exist
RENAMENX oldkey newkey
:1   # renamed
RENAMENX oldkey newkey
:0   # newkey already exists, not renamed
```

---

## Integer / Counter

All integer commands start from 0 if the key does not exist.

### INCR

```zsh
# nc
SET counter 10
+OK
INCR counter
:11
INCR counter
:12

# key does not exist — starts from 0
INCR nonexistent
:1

# CLI
cargo run --bin zumic-cli -- SET counter 10
OK
cargo run --bin zumic-cli -- INCR counter
11
cargo run --bin zumic-cli -- INCR counter
12
cargo run --bin zumic-cli -- INCR nonexistent
1

# CLI raw
cargo run --bin zumic-cli -- --output raw INCR counter
:13

# CLI json
cargo run --bin zumic-cli -- --output json INCR counter
14
```

### INCRBY

```zsh
# nc
INCRBY counter 5
:17

# CLI
cargo run --bin zumic-cli -- INCRBY counter 5
17

# CLI raw
cargo run --bin zumic-cli -- --output raw INCRBY counter 5
:22

# CLI json
cargo run --bin zumic-cli -- --output json INCRBY counter 3
20
```

### DECR

```zsh
# nc
DECR counter
:16

# CLI
cargo run --bin zumic-cli -- DECR counter
16
```

### DECRBY

```zsh
# nc
DECRBY counter 6
:10

# CLI
cargo run --bin zumic-cli -- DECRBY counter 6
10

# CLI json
cargo run --bin zumic-cli -- --output json DECRBY counter 10
10
```

---

## Set

### SADD

```zsh
# nc
SADD myset a b c
:3

SADD myset a   # already exists
:0

# CLI
cargo run --bin zumic-cli -- SADD myset a b c
3
```

### SMEMBERS

```zsh
# nc
SMEMBERS myset
*3
$1
a
$1
b
$1
c

# CLI
cargo run --bin zumic-cli -- SMEMBERS myset
a
b
c
```

### SCARD

```zsh
# nc
SCARD myset
:3

# CLI
cargo run --bin zumic-cli -- SCARD myset
3
```

### SISMEMBER

```zsh
# nc
SISMEMBER myset a
:1

SISMEMBER myset z
:0

# CLI
cargo run --bin zumic-cli -- SISMEMBER myset a
1
```

### SREM

```zsh
# nc
SREM myset a b
:2

# CLI
cargo run --bin zumic-cli -- SREM myset a
1
```

### SRANDMEMBER

```zsh
# nc — returns 1 random member without removing
SRANDMEMBER myset
$1
b

# nc — returns 2 random members
SRANDMEMBER myset 2
*2
$1
b
$1
c
```

### SPOP

```zsh
# nc — removes and returns 1 random member
SPOP myset
$1
c

# nc — removes and returns 2 random members
SPOP myset 2
*2
$1
a
$1
b
```

---

## Geo

### GEOADD

```zsh
# nc
GEOADD cities 2.3522 48.8566 paris
:1

GEOADD cities 13.4050 52.5200 berlin
:1

# CLI
cargo run --bin zumic-cli -- GEOADD cities 2.3522 48.8566 paris
1
```

### GEOPOS

```zsh
# nc
GEOPOS cities paris
*2
$6
2.3522
$6
48.8566

# CLI
cargo run --bin zumic-cli -- GEOPOS cities paris
2.3522 48.8566
```

### GEODIST

```zsh
# nc — distance in km
GEODIST cities paris berlin km
+877.46

# nc — distance in meters (default)
GEODIST cities paris berlin
+877460.12

# CLI
cargo run --bin zumic-cli -- GEODIST cities paris berlin km
877.46
```

### GEORADIUS

```zsh
# nc — find all members within 1000 km of (0, 51)
GEORADIUS cities 0 51 1000 km
*1
...

# CLI
cargo run --bin zumic-cli -- GEORADIUS cities 0 51 1000 km
paris 551.23 2.3522 48.8566
```

---

## Server

### PING

```zsh
# nc
PING
+PONG

PING hello
+hello

# CLI
cargo run --bin zumic-cli -- PING
PONG
```

### QUIT

```zsh
# nc
QUIT
+OK
# connection closed
```

### INFO

Returns server, memory, and stats sections as a bulk string. Pass a section
name (`server`, `memory`, `stats`) to limit the output. The `stats` section
reports `total_commands_processed` since startup, and `memory` reports an
approximate `used_memory`/`used_memory_human`.

```zsh
# nc
INFO stats

# Stats
total_keys:1
total_commands_processed:42

# CLI
cargo run --bin zumic-cli -- INFO stats

# Stats
total_keys:6
total_commands_processed:49
...

```

### SLOWLOG

Inspects the bounded in-memory slow-query log. `GET` returns the most recent
entries (newest first), `LEN` returns the number of retained entries, and
`RESET` clears the log. `GET` accepts an optional count (default `10`).

```zsh
# nc
SLOWLOG LEN
:0

# CLI
cargo run --bin zumic-cli -- SLOWLOG LEN
0

SLOWLOG GET 10
*0

# CLI
cargo run --bin zumic-cli -- SLOWLOG GET 10
[]

SLOWLOG RESET
+OK

# CLI
cargo run --bin zumic-cli -- SLOWLOG RESET
OK
```

Slow queries are recorded when their duration exceeds the
`slowlog-log-slower-than` threshold (microseconds). At most `slowlog-max-len`
entries are retained.

---

## Wire vs CLI output

| Wire (ZSP)   | CLI pretty    | CLI json        |
| ------------ | ------------- | --------------- |
| `+OK`        | `OK`          | `"OK"`          |
| `+bar`       | `bar`         | `"bar"`         |
| `:1`         | `1`           | `1`             |
| `$-1`        | `(nil)`       | `null`          |
| `*3` + bulks | list per line | `["a","b","c"]` |
