![Neru](.github/banner.webp)

**Neru is a sharded, in-memory key-value store written in Rust.** Run it as a TCP server for a subset of Redis commands
over pipelined RESP2, or embed the async store in a Rust application without a Tokio
runtime.

**Neru is VERY fast on pipelined reads.** On a 32-vCPU EC2 host over TCP loopback, Neru served **22.31 million
4 KiB GET hits per second**, **30.58×** the throughput of Redis 8.10.4 with 32 connections at pipeline depth 16.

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

### Run with Docker

Publishing a GitHub release builds a Linux AMD64 image in `ghcr.io/thilapia/neru`.
Use the release tag when pulling either a stable release or a prerelease. For example, a release tagged
`v0.1.0-alpha.1` can be pulled with `docker pull ghcr.io/thilapia/neru:v0.1.0-alpha.1`.

Build from the repository root and publish the server on loopback.

```sh
docker build -f docker/Dockerfile -t neru:local .
docker run --rm -p 127.0.0.1:6379:6379 neru:local
```

The Debian slim image runs the release binary with glibc and jemalloc configured for four arenas.
Neru sizes its I/O worker pool from the CPUs available to the container. To use a custom configuration,
mount your TOML file at `/etc/neru/neru.toml`.

On a dedicated 32-vCPU Linux host, this command applies the worker, shard and memory settings from the
native EC2 benchmark. Its 46.18 GiB budget covers key and value bytes. Allow additional memory for the
server, indexes and connection buffers.

```sh
docker run --rm --network host \
  -e NERU_LISTEN_ADDR=127.0.0.1:6379 -e TOKIO_WORKER_THREADS=32 \
  -e NERU_SHARD_COUNT=128 -e NERU_INITIAL_ENTRIES_PER_SHARD=256 \
  -e NERU_BYTE_LIMIT_PER_SHARD=387416064 -e NERU_QUEUED_REQUEST_BYTES_PER_SHARD=3670014 \
  neru:local
```

## Alpha benchmarks

On the same host, the previous Neru build served 6.20 million 4 KiB GET hits/s. The new build served 22.31 million
and cut p99 latency for a 16-command GET pipeline from **304.28 µs to 29.66 µs**. With a single connection issuing
one 4 KiB GET at a time, Neru reached **1.03×** Redis throughput.

![Neru throughput divided by Redis throughput on native EC2 loopback, with 32 connections at pipeline depth 16. For 4 KiB values, GET hits reached 30.58×, the 90% GET mix reached 16.18×, SET overwrites reached 37.00×, and cold SET inserts reached 6.85×. For 32-byte values, GET hits reached 19.11×.](.github/benchmark-throughput.svg)

<details>
<summary>Throughput for all 10 workloads</summary>

| Workload | Neru (ops/s) | Redis 8.10.4 (ops/s) | Neru / Redis |
|---|---:|---:|---:|
| 4 KiB GET hit | 22,308,172 | 729,583 | 30.58× |
| 32 B GET hit | 29,022,354 | 1,518,685 | 19.11× |
| 4 KiB, 90% GET hits / 10% SET overwrites | 12,969,748 | 801,590 | 16.18× |
| 4 KiB SET overwrite | 16,384,772 | 442,773 | 37.00× |
| 4 KiB cold SET insert | 2,204,167 | 322,000 | 6.85× |
| Alternating SET and DEL of an existing key | 11,773,828 | 1,389,803 | 8.47× |
| TTL | 30,559,908 | 1,609,877 | 18.98× |
| Two-key DEL miss | 4,279,198 | 1,519,850 | 2.82× |
| PING | 50,231,898 | 1,827,077 | 27.49× |
| 4 KiB GET hit, one connection at depth 1 | 140,640 | 136,068 | 1.03× |

</details>

The client and each server ran natively on the same 32-vCPU EC2 `c8a.8xlarge` over TCP loopback. Results are
medians of four interleaved trials per server and workload. Pipelined runs used 32 connections at depth 16.
Warm workloads started with 10,000 keys and ran for two timed seconds after a one-second warmup. Cold inserts
filled an empty server with 10,000 keys. The client checked every reply. Neru (`249c109`) used 32 I/O workers,
128 shards, four jemalloc arenas and a 46.18 GiB key/value budget. Redis used its default threading settings
with persistence disabled.

In a separate test with 31 readers and one writer sharing a single key, the writer dropped from 182,351 SET/s
on the previous Neru build to 114,230 SET/s. On Docker Desktop, pipelined 4 KiB GET hits reached 5.32× Redis throughput.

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
