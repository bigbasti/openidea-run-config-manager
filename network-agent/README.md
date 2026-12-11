# Network agent

The Java 8-compatible in-process agent captures HTTP exchanges for the Spring Boot network monitor. It is the agent of the VS Code extension, copied unchanged. Build with `MVN=/path/to/mvn ./build.sh` in this directory: it writes `../assets/rcm-network-agent.jar`, which the plugin embeds (`src/netmon/mod.rs`, `include_bytes!`). Maven `-q verify` in this directory runs the agent tests; `it/` holds Boot 2, Boot 3 and WebFlux fixture apps. The receiving side of the wire format below is `../net-relay/` plus `src/netmon/`.

## Instrumentation

| Surface | Matched classes / methods | Notes |
|---|---|---|
| Servlet | javax/jakarta HttpServlet `service` | Bodies teed only when consumed or written; servlet-thread parent correlation |
| WebFlux | HttpWebHandlerAdapter `handle` | No bodies or reactive correlation |
| Spring client | AbstractClientHttpRequest `execute` | RestTemplate / RestClient; nested clients suppressed |
| WebClient | ExchangeFunction `exchange` | Bodies unsupported |
| Apache | HttpClient 4 and 5 classic | Async HC5 outside WebClient unsupported |
| OkHttp | RealCall 3/4 | Response bodies are copied as the application reads them (never read ahead); recorded at EOF/close. OkHttp 3 reflective support is best-effort |
| JDK | HttpClientImpl `send` / `sendAsync`; HttpURLConnection | JDK HttpClient request publishers are not captured |

Raw Reactor Netty clients are not instrumented. Text bodies are limited to 262144 bytes; binary bodies are skipped. Header and query/form secret masking is enabled by default; JSON bodies are not redacted.

## Known limitations

- Bodies written during a container ERROR or ASYNC re-dispatch (Spring's error-page JSON, `DeferredResult`/`Callable` results) are not attached to the already-recorded exchange; its status and headers are still correct.
- An `HttpURLConnection` call stays `pending` when the app swallows the 4xx/5xx `getInputStream` exception without reading `getErrorStream`, or reads only the status of a response that has a body: the exchange ends on stream EOF/close.
- Spring Boot java-main argv elements containing whitespace are shell-quoted by the extension (POSIX single quotes, double quotes on Windows), because the run terminal joins argv with spaces.

## Design and wire format

Premain appends the shaded agent jar to the bootstrap classloader and reflectively starts the agent, making advice visible to application classloaders. Advice suppresses `Throwable`, the bounded sender never blocks application threads, and streams are never eagerly read or buffered before delivery. The receiver listens on loopback; the agent sends UTF-8 NDJSON `hello`, `start`, `end`, `body`, `config` and `stats` messages. `web-src/src/network/types.ts` describes the wire fields.

Servlet tests use Jetty 9.4 for javax and Tomcat 10.1 for jakarta; WebFlux is exercised by the Boot 3 integration fixture.
