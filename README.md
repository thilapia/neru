![Neru wordmark beside two translucent data tiles](.github/banner.webp)

**Neru is a lightweight, in-memory key-value store written in Rust.** Run it as a TCP server for a small subset of Redis
commands, or use the synchronous store directly in a Rust application.

Neru is lighter in scope than Redis. The core handles sharded storage, binary keys and values, expiration, and a shared
byte budget. The server adds RESP2 and Tokio on top.

## Alpha benchmark results

**Neru is still in alpha, and it already outpaced Redis in our concurrent pipelining tests.** With 32 clients and
4 KiB values, Neru with jemalloc delivered **4.7× the cold insert throughput**, **3.4× the GET hit throughput**,
and **3.1× the mixed-workload throughput** of Redis 8.10.4.

![Pipelined throughput for Neru and Redis. Neru reached 667k inserts, 1.79M GET hits, and 1.71M mixed operations per second. Redis reached 143k, 523k, and 544k respectively.](.github/benchmark-throughput.svg)

Both servers ran in x86_64 Alpine containers on the same Ryzen 9 7950X3D PC with the same RESP2 client over TCP
loopback. Each trial used 10,000 keys and a pipeline depth of 16. The chart shows the median of three trials.
Inserts started with an empty store, GET hits ran for one second, and the two-second mixed workload used 90% GET
hits and 10% same-size SET overwrites. Redis ran with snapshots and AOF disabled.

Peak server RSS was **88 MiB for Neru** and **79 MiB for Redis** in this setup. With one client and no pipelining,
throughput was close. The chart uses a benchmark build of Neru with jemalloc configured for four arenas.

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

The server listens on `0.0.0.0:6379` with 16 shards and a 64 MiB budget for stored key and value bytes. It currently has
no authentication or TLS. Keep it on a trusted network while experimenting. Ctrl+C stops new connections and gives
active replies time to finish.

## What works today

| Command                         | Behavior                                                                                    |
|---------------------------------|---------------------------------------------------------------------------------------------|
| `PING [message]`                | Returns `PONG` or echoes the message.                                                       |
| `GET key`                       | Reads a live value or returns nil.                                                          |
| `SET key value`                 | Writes a value and clears any existing expiration.                                          |
| `SET key value PX milliseconds` | Writes a value with a TTL in milliseconds.                                                  |
| `SETEX key seconds value`       | Writes a value with a TTL in whole seconds.                                                 |
| `EXPIRE key seconds`            | Sets a timeout on a live key. Zero or negative timeouts delete it immediately.              |
| `TTL key`                       | Returns remaining seconds, `-1` for a persistent key, or `-2` for a missing or expired key. |
| `DEL key [key ...]`             | Deletes keys and returns the number of live keys removed.                                   |

The server handles pipelined RESP2 commands. Client support depends on whether the client can use RESP2 and stick to the
commands above. Other connections can interleave operations between keys in a multi-key `DEL`. RESP3, persistence,
replication, clustering, and transactions are absent at this stage. Restarting the server clears the data.

Expired entries stop appearing in reads. Overwriting or deleting the key reclaims those bytes. The byte budget
covers key and value payloads. Hash-map overhead, entry metadata, and network buffers sit outside that budget.

## Embed the store

[`neru-store`](crates/neru-store) exposes synchronous `Store::get`, `Store::set`, and `Store::del` methods over binary
keys. It has no
dependency on Tokio or the network server, so a Rust application can use it in-process today. [
`neru-server`](crates/neru-server) is the standalone TCP adapter for that same core.

The core was designed with portability in mind. Supporting WASM32 builds of the store is a future goal.

## Development

```sh
cargo test --workspace
```

Released under the [Unlicense](COPYING).
