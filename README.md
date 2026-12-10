![Neru wordmark beside two translucent data tiles](.github/banner.webp)

**Neru is a lightweight, in-memory key-value store written in Rust.** Run it as a TCP server for a small subset of Redis
commands, or use the synchronous store directly in a Rust application.

Neru is lighter in scope than Redis. The core handles sharded storage, binary keys and values, expiration, and a shared
byte budget. The server adds RESP2 and Tokio on top.

## Alpha benchmark results

With 32 clients at pipeline depth 16, Neru served **2.834 million 4 KiB GET hits/s**, or **4.71×** the
throughput of Redis 8.10.4. The same client measured **4.33×** Redis's throughput on a 90% GET / 10% SET
mix and **9.90×** on same-size SET overwrites.

![Pipelined Neru throughput relative to Redis 8.10.4. GET hits 4.71×, mixed GET/SET 4.33×, SET overwrites 9.90×, cold inserts 6.43×, TTL on persistent keys 4.22×, and two-key DEL misses 1.55×.](.github/benchmark-throughput.svg)

The chart shows four-trial medians on TCP loopback in a Debian glibc container. The GET and SET workloads
used 10,000 keys and 4 KiB values. Neru used 64 shards, four jemalloc arenas and a 16 MiB request queue byte
limit per shard. Redis ran with snapshots and AOF disabled. With one client issuing one GET at a time,
Neru reached **30.8k ops/s** and Redis **32.0k ops/s**. Their trial ranges overlapped.

Compared with Neru at `a297469`, pipelined TTL on persistent keys rose from **536k to 4.99M ops/s**,
and DEL on two missing keys rose from **381k to 1.78M commands/s**. In separate allocation runs, same-size
4 KiB SET overwrites went from **2.033 to 0.084 heap allocations per command**. A newly connected idle
client cost about one additional allocation.
[Benchmark setup, allocation counts, and all ten workloads](benchmarks/server-profile/implementation/README.md) · [Earlier reply-batching results](benchmarks/reply-writer-admission/README.md)

## Try it

From the repository root, with Rust 1.100.1 or newer:

```sh
cargo run -p neru-server
```

In another terminal, with `redis-cli` installed:

```sh
redis-cli -2 PING
redis-cli -2 SET greeting hello
redis-cli -2 GET greeting
redis-cli -2 SET flash hello PX 1500
redis-cli -2 SETEX session 60 active
redis-cli -2 EXPIRE greeting 30
redis-cli -2 TTL greeting
redis-cli -2 DEL greeting session
```

The server listens on `0.0.0.0:6379` with 16 shards capped at 4 MiB each. An entry must fit in the shard that owns its
key. The server currently has no authentication or TLS. Keep it on a trusted network while experimenting. Ctrl+C
stops new connections and gives active replies time to finish.

## Server settings

The server loads `neru.toml` from its working directory when present. Set `NERU_CONFIG` to load a file from another
path. An unreadable or invalid configuration file fails startup. Omitted settings use the defaults below, and
environment variables override individual settings in the file. Either source can be used on its own.

```toml
listen_addr = "127.0.0.1:6379"
shutdown_grace_ms = 5_000

[store]
shard_count = 8
byte_limit_per_shard = 8_388_608
eviction_policy = "clock"

[connection]
max_frame_bytes = 8_388_608
```

| TOML key | Environment variable | Default | Purpose |
| --- | --- | --- | --- |
| `listen_addr` | `NERU_LISTEN_ADDR` | `0.0.0.0:6379` | TCP bind address. |
| `store.shard_count` | `NERU_SHARD_COUNT` | `16` | Dedicated shard threads. |
| `store.byte_limit_per_shard` | `NERU_BYTE_LIMIT_PER_SHARD` | `4194304` | Charged key and value bytes per shard, including leased values. |
| `store.initial_entries_per_shard` | `NERU_INITIAL_ENTRIES_PER_SHARD` | `0` | Index entries to reserve per shard on startup. |
| `store.queue_depth` | `NERU_SHARD_QUEUE_DEPTH` | `64` | Commands buffered in each shard inbox. |
| `store.queued_request_bytes_per_shard` | `NERU_QUEUED_REQUEST_BYTES_PER_SHARD` | Unset | Optional logical request byte limit per shard inbox. |
| `store.eviction_policy` | `NERU_EVICTION_POLICY` | `noeviction` | Use `clock` to let the shard evict live keys under memory pressure. |
| `store.eviction_scan_limit` | `NERU_EVICTION_SCAN_LIMIT` | `128` | Maximum CLOCK slots visited during a write admission. |
| `store.expiration_batch_limit` | `NERU_EXPIRATION_BATCH_LIMIT` | `64` | Maximum expired keys removed per maintenance pass. |
| `store.maintenance_interval_ms` | `NERU_MAINTENANCE_INTERVAL_MS` | `60000` | Maximum timed wait on the inbox while a deadline is scheduled. |
| `connection.max_frame_bytes` | `NERU_MAX_FRAME_BYTES` | `536870912` | Maximum wire length of one RESP2 request. |
| `connection.replies_per_batch` | `NERU_REPLIES_PER_BATCH` | `64` | Number of replies that triggers a flush. |
| `connection.pending_reply_bytes` | `NERU_PENDING_REPLY_BYTES` | `262144` | Pending reply bytes that trigger a flush. A single reply can exceed this threshold. |
| `shutdown_grace_ms` | `NERU_SHUTDOWN_GRACE_MS` | `5000` | Time allowed for active connections to finish. |

## What works today

| Command                         | Behavior                                                                                    |
|---------------------------------|---------------------------------------------------------------------------------------------|
| `PING [message]`                | Returns `PONG` or echoes the message.                                                       |
| `GET key`                       | Reads a live value or returns nil.                                                          |
| `SET key value [options]`       | Supports `NX`, `XX`, `GET`, `EX`, `PX`, `EXAT`, `PXAT`, and `KEEPTTL`.                       |
| `SETEX key seconds value`       | Writes a value with a TTL in whole seconds.                                                 |
| `EXPIRE key seconds`            | Sets a timeout in seconds, with `NX`, `XX`, `GT`, and `LT` conditions.                      |
| `PEXPIRE key milliseconds`      | Sets a timeout in milliseconds, with the same conditions.                                   |
| `TTL key` / `PTTL key`          | Returns remaining seconds or milliseconds, `-1` for a persistent key, or `-2` for a missing key. |
| `DEL key [key ...]`             | Deletes keys and returns the number of live keys removed.                                   |

The server handles pipelined RESP2 commands. Client support depends on whether the client can use RESP2 and stick to the
commands above. Other connections can interleave operations between keys in a multi-key `DEL`. RESP3, persistence,
replication, clustering, and transactions are absent at this stage. Restarting the server clears the data.

Expired entries stop appearing in reads. An outstanding reply keeps its value bytes charged until the reply finishes
or the connection closes. The byte budget covers key and value backing. Hash-map overhead, entry metadata, and network
buffers sit outside that budget.

## Embed the store

[`neru-store`](crates/neru-store) exposes async `Store::get`, `Store::set`, and `Store::del` methods over binary keys.
It runs its own shard threads and can be used in-process without Tokio. [`neru-server`](crates/neru-server) is the
standalone TCP adapter for that same core.

The core was designed with portability in mind. Supporting WASM32 builds of the store is a future goal.

## Development

```sh
cargo test --workspace
```

Released under the [Unlicense](COPYING).
