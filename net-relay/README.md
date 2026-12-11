# Network monitor relay

The loopback receiver of the network agent (`../network-agent/`) for the OpenIDEA plugin, which
cannot listen on a port itself. `java -jar rcm-net-relay.jar <port>` listens on `127.0.0.1:<port>`
and copies every line it receives to stdout, tagged with its connection:

```
!listening <port>          first line (or `!error <message>`, then it exits)
<conn>\t!open
<conn>\t<the agent's NDJSON line>
<conn>\t!close
```

A connection that sends no line within 5 s, or a line over 4 MiB, is closed. stdin takes
`close <conn>` (the plugin rejects a connection whose `hello` isn't its run's); the relay exits when
stdin ends. Java 8 bytecode, no dependencies.

Build: `./build.sh` (any JDK 9+) writes `../assets/rcm-net-relay.jar`, which the plugin embeds
(`src/netmon/mod.rs`, `include_bytes!`).
