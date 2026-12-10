![Neru](.github/banner.webp)

**Neru is a sharded, in-memory key-value store written in Rust.** Run it as a TCP server for a subset of Redis commands
over pipelined RESP2, or embed the async store in a Rust application without a Tokio
runtime.

Each shard has a byte budget for binary keys and values. GET replies share the stored value through a read lease, and
same-size SET overwrites can reuse the buffer once readers release it.

## Quick start

From the repository root, start the server with Rust 1.100.1 or newer.

```sh
cargo run --release -p neru-server
```

In another terminal, write a key with a 60-second lifetime and read it back.

```sh
redis-cli -2 SET greeting hello EX 60
redis-cli -2 GET greeting
# "hello"
```

The default listener is `0.0.0.0:6379`. Use a trusted network or bind to loopback for local use. The server has no
authentication or TLS, and restarting it clears all keys.

## Alpha benchmarks

Neru served **2.83 million 4 KiB GET hits/s**, **4.71×** the throughput of Redis 8.10.4. Same-size SET overwrites
reached **2.70 million/s** (**9.90×** Redis) and averaged **0.084 heap allocations per command** in a separate
instrumented run.

![Pipelined throughput relative to Redis 8.10.4. GET hits 4.71×, 90% GET and 10% SET 4.33×, SET overwrites 9.90×, cold inserts 6.43×, TTL on persistent keys 4.22×, and two-key DEL misses 1.55×.](.github/benchmark-throughput.svg)

The chart shows four-trial medians with 32 clients at pipeline depth 16 over TCP loopback in a Debian glibc container.
The GET and SET workloads used 10,000 keys and 4 KiB values. Neru used 64 shards and four jemalloc arenas. Redis ran
with persistence disabled. With one client issuing one GET at a time, Neru reached 30.8k ops/s and Redis reached 32.0k
ops/s, with overlapping trial ranges.

## Supported commands

| Command                   | Behavior                                                                                             |
|---------------------------|------------------------------------------------------------------------------------------------------|
| `PING [message]`          | Returns `PONG` or echoes the message.                                                                |
| `GET key`                 | Returns the value, or nil if the key is missing or expired.                                          |
| `SET key value [options]` | Supports `NX`, `XX`, `GET`, `EX`, `PX`, `EXAT`, `PXAT`, and `KEEPTTL`.                               |
| `SETEX key seconds value` | Stores a value with a lifetime in seconds.                                                           |
| `EXPIRE` / `PEXPIRE`      | Sets a timeout in seconds or milliseconds. Both support `NX`, `XX`, `GT`, and `LT`.                  |
| `TTL` / `PTTL`            | Returns the remaining seconds or milliseconds, `-1` for a persistent key, or `-2` for a missing key. |
| `DEL key [key ...]`       | Returns the number of live keys removed. Other clients can interleave operations between keys.       |

## Configuration

The server defaults to 16 shards with 4 MiB each for key and value storage. A leased value stays charged until its last
reader releases it. Indexes and network buffers sit outside this budget.

To bind locally and enable CLOCK eviction, save this as `neru.toml` in the server’s working directory. Set `NERU_CONFIG`
to use another path. Environment variables override individual file settings.

```toml
listen_addr = "127.0.0.1:6379"

[store]
eviction_policy = "clock"
```

<details>
<summary>All server settings and defaults</summary>

| TOML key                               | Environment variable                  |        Default |
|----------------------------------------|---------------------------------------|---------------:|
| `listen_addr`                          | `NERU_LISTEN_ADDR`                    | `0.0.0.0:6379` |
| `shutdown_grace_ms`                    | `NERU_SHUTDOWN_GRACE_MS`              |           5000 |
| `store.shard_count`                    | `NERU_SHARD_COUNT`                    |             16 |
| `store.byte_limit_per_shard`           | `NERU_BYTE_LIMIT_PER_SHARD`           |        4194304 |
| `store.initial_entries_per_shard`      | `NERU_INITIAL_ENTRIES_PER_SHARD`      |              0 |
| `store.queue_depth`                    | `NERU_SHARD_QUEUE_DEPTH`              |             64 |
| `store.queued_request_bytes_per_shard` | `NERU_QUEUED_REQUEST_BYTES_PER_SHARD` |          Unset |
| `store.eviction_policy`                | `NERU_EVICTION_POLICY`                |   `noeviction` |
| `store.eviction_scan_limit`            | `NERU_EVICTION_SCAN_LIMIT`            |            128 |
| `store.expiration_batch_limit`         | `NERU_EXPIRATION_BATCH_LIMIT`         |             64 |
| `store.maintenance_interval_ms`        | `NERU_MAINTENANCE_INTERVAL_MS`        |          60000 |
| `connection.max_frame_bytes`           | `NERU_MAX_FRAME_BYTES`                |      536870912 |
| `connection.replies_per_batch`         | `NERU_REPLIES_PER_BATCH`              |             64 |
| `connection.pending_reply_bytes`       | `NERU_PENDING_REPLY_BYTES`            |         262144 |

</details>

Run the workspace tests with `cargo test --workspace`. Released under the [Unlicense](COPYING).
