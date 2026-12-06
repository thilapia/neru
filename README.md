![Neru wordmark beside two translucent data tiles](.github/banner.webp)

**Neru is a lightweight, in-memory key-value store written in Rust.** Run it as a TCP server for a small subset of Redis
commands, or use the synchronous store directly in a Rust application.

Neru is lighter in scope than Redis. The core handles sharded storage, binary keys and values, expiration, and a shared
byte budget. The server adds RESP2 and Tokio on top. There are no comparative benchmarks yet for throughput, latency, or
memory use.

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
redis-cli -2 SETEX session 60 active
```

The server listens on `0.0.0.0:6379` with 16 shards and a 64 MiB budget for stored key and value bytes. It currently has
no authentication or TLS. Keep it on a trusted network while experimenting. Ctrl+C stops new connections and gives
active replies time to finish.

## What works today

| Command                   | Behavior                                           |
|---------------------------|----------------------------------------------------|
| `PING [message]`          | Returns `PONG` or echoes the message.              |
| `GET key`                 | Reads a live value or returns nil.                 |
| `SET key value`           | Writes a value and clears any existing expiration. |
| `SETEX key seconds value` | Writes a value with a TTL in whole seconds.        |

The server handles pipelined RESP2 commands. Client support depends on whether the client can use RESP2 and stick to the
commands above. RESP3, persistence, replication, clustering, and transactions are absent at this stage. Restarting the
server clears the data.

Expired entries stop appearing in reads, but their bytes remain charged until the key is overwritten. The byte budget
covers key and value payloads. Hash-map overhead, entry metadata, and network buffers sit outside that budget.

## Embed the store

[`neru-store`](crates/neru-store) exposes synchronous `Store::get` and `Store::set` methods over binary keys. It has no
dependency on Tokio or the network server, so a Rust application can use it in-process today. [
`neru-server`](crates/neru-server) is the standalone TCP adapter for that same core.

The core was designed with portability in mind. Supporting WASM32 builds of the store is a future goal.

## Development

```sh
cargo test --workspace
```

Released under the [Unlicense](COPYING).
