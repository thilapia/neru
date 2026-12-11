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

With **256 shards**, Neru served **6.24 million 4 KiB GET hits/s** and **5.47 million 4 KiB SET overwrites/s**.
A mix of 90% GET hits and 10% overwrites reached **6.34 million ops/s**. Neru and its client ran natively on
the same 32-vCPU EC2 `c8a.8xlarge` Spot instance over TCP loopback (`127.0.0.1`).

![256-shard Neru throughput relative to an earlier Redis 8.10.4 native EC2 loopback run. For 4 KiB values, GET hits reached 8.63×, 90% GET and 10% SET reached 8.01×, SET overwrites reached 12.34×, and cold SET inserts reached 5.02×. For 32-byte values, GET hits reached 5.19×.](.github/benchmark-throughput.svg)

The chart compares Neru's three-trial medians with four-trial medians from an earlier Redis 8.10.4 loopback run
on the same instance type. Both runs used 32 client connections at pipeline depth 16 and 10,000 keys. Neru used
four jemalloc arenas and a 46.18 GiB total key/value budget. Redis ran with persistence disabled.

For 4 KiB GET hits, 256 shards delivered **13.4% more throughput** than the 64-shard control in the same sweep.
Median pipeline p99 fell from 380 to 305 µs, while median peak server memory (RSS) rose from 60.8 to 78.6 MiB.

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

The listener assigns connections round-robin to I/O workers. Each worker polls its own sockets and runs their
command handlers. Set `TOKIO_WORKER_THREADS` to override the default of one I/O worker per available logical CPU.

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
