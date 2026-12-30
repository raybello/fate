# Phase 3 client performance

## Networked Quarry Rush startup

The 60 fps gate applies during steady play. The full capture also includes
client startup, joining, and the server countdown. The longest CPU frame in
each capture was among the first seven rendered frames, before the server
entered Running.

| Build | Peak startup CPU frame | Frame from first render | Steady sample | Worst steady CPU frame | Worst steady frame interval |
| --- | ---: | ---: | ---: | ---: | ---: |
| Single-threaded | 274.2 ms | 7 | 999 frames | 3.5 ms | 16.7 ms |
| Six Rayon workers | 230.1 ms | 6 | 984 frames | 4.0 ms | 16.7 ms |

Both WebGPU captures used WebSocket fallback on the same local activity
setup. Frame positions are one-based. The steady samples begin 13 seconds
into the frame log, after the Running transition in both server logs.
Neither sample contains a frame interval over 33 ms.

The frame log records main-thread cost and intervals. It identifies the
startup window and leaves the cause of the longest frame unresolved.
`fate-65-smooth-start` slices offline scene construction and rehearses the
scene on a worker. Re-measure the network join path once smooth-start and
the client stack are both on main.

See [Threading](../architecture/threading.md#networked-quarry-rush) for the
full capture results and setup.
