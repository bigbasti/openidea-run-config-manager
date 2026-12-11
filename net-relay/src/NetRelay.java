import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * The loopback receiver of the network agent for the OpenIDEA plugin, which cannot listen on a
 * port itself. It listens on 127.0.0.1:&lt;port&gt; and copies every line the agent sends to stdout,
 * tagged with its connection: {@code <conn>\t<line>}, plus {@code <conn>\t!open} and
 * {@code <conn>\t!close}. The first line is {@code !listening <port>} or {@code !error <message>}.
 *
 * <p>A connection that sends no line within 5 s, or a line over 4 MiB, is closed. stdin takes
 * {@code close <conn>} (the plugin rejects a connection that isn't its run's agent); the relay
 * exits when stdin ends, i.e. when the plugin goes. Java 8.
 */
public final class NetRelay {
    static final int MAX_LINE = 4 * 1024 * 1024;
    static final int FIRST_LINE_TIMEOUT_MS = 5000;

    private static final Object OUT_LOCK = new Object();
    private static Writer out;
    private static final Map<Integer, Socket> CONNECTIONS = new ConcurrentHashMap<Integer, Socket>();
    private static final AtomicInteger NEXT = new AtomicInteger();

    public static void main(String[] args) throws Exception {
        out = new BufferedWriter(new OutputStreamWriter(System.out, StandardCharsets.UTF_8));
        final ServerSocket server;
        try {
            int port = Integer.parseInt(args[0]);
            server = new ServerSocket(port, 50, InetAddress.getByName("127.0.0.1"));
        } catch (Exception e) {
            emit("!error " + String.valueOf(e.getMessage()).replace('\n', ' '));
            System.exit(1);
            return;
        }
        emit("!listening " + server.getLocalPort());
        Thread stdin = new Thread(new Runnable() { public void run() { readCommands(); } }, "rcm-relay-stdin");
        stdin.setDaemon(true);
        stdin.start();
        while (true) {
            final Socket socket = server.accept();
            final int id = NEXT.incrementAndGet();
            CONNECTIONS.put(id, socket);
            Thread t = new Thread(new Runnable() { public void run() { serve(id, socket); } }, "rcm-relay-" + id);
            t.setDaemon(true);
            t.start();
        }
    }

    private static void readCommands() {
        try {
            BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
            String line;
            while ((line = in.readLine()) != null) {
                if (line.startsWith("close ")) {
                    try {
                        Socket s = CONNECTIONS.get(Integer.parseInt(line.substring(6).trim()));
                        if (s != null) s.close();
                    } catch (Exception ignored) {
                        // a bad command or an already closed socket
                    }
                }
            }
        } catch (IOException ignored) {
            // stdin gone
        }
        System.exit(0);
    }

    private static void serve(int id, Socket socket) {
        emit(id + "\t!open");
        try {
            socket.setSoTimeout(FIRST_LINE_TIMEOUT_MS);
            InputStream in = socket.getInputStream();
            ByteArrayOutputStream line = new ByteArrayOutputStream(8192);
            byte[] buf = new byte[65536];
            boolean first = true;
            int n;
            while ((n = in.read(buf)) >= 0) {
                int start = 0;
                for (int i = 0; i < n; i++) {
                    if (buf[i] == '\n') {
                        line.write(buf, start, i - start);
                        String text = new String(line.toByteArray(), StandardCharsets.UTF_8);
                        line.reset();
                        start = i + 1;
                        if (text.endsWith("\r")) text = text.substring(0, text.length() - 1);
                        if (text.isEmpty()) continue;
                        emit(id + "\t" + text);
                        if (first) {
                            first = false;
                            socket.setSoTimeout(0);
                        }
                    }
                }
                line.write(buf, start, n - start);
                if (line.size() > MAX_LINE) break;
            }
        } catch (IOException ignored) {
            // timeout, reset or closed by "close <id>"
        } finally {
            CONNECTIONS.remove(id);
            try { socket.close(); } catch (IOException ignored) { }
            emit(id + "\t!close");
        }
    }

    static void emit(String line) {
        synchronized (OUT_LOCK) {
            try {
                out.write(line);
                out.write('\n');
                out.flush();
            } catch (IOException e) {
                System.exit(0);
            }
        }
    }
}
