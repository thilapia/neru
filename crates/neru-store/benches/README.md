# Raw store benchmarks

Run from the workspace root.

```sh
cargo bench -p neru-store --bench raw_store
cargo bench -p neru-store --bench raw_store -- set_insert
cargo bench -p neru-store --bench raw_store -- --test
```

The last command exercises each case once. For a timed run, Criterion reports the
time per full key sweep and throughput in operations per second.

The suite calls `Store::get` and `Store::set` in-process on one thread, with
16 shards and the server's 64 MiB key/value budget. It sweeps 1,000 or 10,000
distinct 16-byte keys in a fixed, permuted order. The source payload is built
outside the timer. Timed writes include allocating and copying it into a new
`Entry`. Timed reads include obtaining and dropping the returned entry.

| Workload                 | Measured operation                                                                                        | Value sizes              |
|--------------------------|-----------------------------------------------------------------------------------------------------------|--------------------------|
| `get_hit`                | Read preloaded keys with live values.                                                                     | 64 B, 1 KiB, 4 KiB       |
| `get_miss`               | Probe absent keys against a preloaded store.                                                              | 64 B for resident values |
| `get_expired`            | Read keys whose expiry timestamps are already in the past.                                                | 64 B                     |
| `set_insert`             | Insert distinct keys into a fresh store, including hash table growth.                                     | 64 B, 1 KiB, 4 KiB       |
| `set_overwrite`          | Replace preloaded values with values of the same size.                                                    | 64 B, 1 KiB, 4 KiB       |
| `mixed_read_write_90_10` | Sweep a preloaded keyset with 90% GET hits and 10% same-size overwrites, rotating which keys get written. | 64 B, 1 KiB, 4 KiB       |

Store construction, preloading, and fixture teardown are outside the
measurements. A 10,000-key sweep with 4 KiB values accounts for about 39 MiB
of keys and values.

## Redis comparison scenarios

Use the Criterion measurements as the in-process Neru baseline. For a server
comparison, run Neru and Redis one at a time in Linux x86_64 Alpine containers on
the same host. Pin the Redis image by digest and record the Neru build, CPU and
memory limits, and Redis configuration. Disable Redis snapshots and AOF for
the in-memory comparison, and keep datasets below the memory caps.

Replay the same binary keys and operation trace with one RESP2 client over the
same TCP path. Each key is the ASCII prefix `neru:key` followed by an 8-byte
big-endian ID. Sweep index `i` visits ID `(i * 997) % key_count`, with an
additional offset of `key_count` for misses. Start with one connection and
pipeline depth 1. Then try 8 and 32 connections with depths 1 and 16 to measure
throughput and client-observed p50, p95, and p99 latency under load.
[Redis benchmark guide](https://redis.io/docs/latest/operate/oss_and_stack/management/optimization/benchmarks/)

| Scenario                   | How to match the runs                                                                                                                                                                                                                                                          |
|----------------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| GET hits and misses        | Preload identical datasets and probe existing and disjoint key ranges in separate runs.                                                                                                                                                                                        |
| SET inserts and overwrites | Start inserts with an empty database for each run. Preload every key before measuring overwrites.                                                                                                                                                                              |
| Mixed traffic              | Replay the 90/10 trace on both servers. Add a hot-key variant to measure contention.                                                                                                                                                                                           |
| TTL behavior               | Compare live `SETEX` writes and GETs before and after expiry. Track memory usage separately because Redis can reclaim expired keys and Neru retains their bytes until overwrite. [Redis expiry behavior](https://redis.io/docs/latest/commands/expire/#how-redis-expires-keys) |
