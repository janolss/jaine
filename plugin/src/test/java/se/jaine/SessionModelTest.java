package se.jaine;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JLabel;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

public final class SessionModelTest {
  private static final String TOKEN = "synthetic-secret-token";
  private static final String SESSION = "session-1";
  private static final AtomicReference<String> selected = new AtomicReference<>("initial");
  private static final AtomicReference<String> provider = new AtomicReference<>("reachable");
  private static final AtomicInteger postStatus = new AtomicInteger(200);
  private static final AtomicInteger readStatus = new AtomicInteger(200);
  private static final AtomicBoolean ackOnly = new AtomicBoolean(false);
  private static final AtomicInteger posts = new AtomicInteger();
  private static final AtomicInteger providerGets = new AtomicInteger();
  private static final AtomicReference<CountDownLatch> blocked = new AtomicReference<>();
  private static final AtomicReference<CountDownLatch> release = new AtomicReference<>();
  private static final CountDownLatch readStarted = new CountDownLatch(1);
  private static final CountDownLatch releaseRead = new CountDownLatch(1);
  private static final AtomicInteger reads = new AtomicInteger();

  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
  }
  private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); }
  private static void reply(HttpExchange e, int code, String json) throws Exception {
    byte[] b = json.getBytes(StandardCharsets.UTF_8); e.sendResponseHeaders(code, b.length);
    e.getResponseBody().write(b); e.close();
  }
  private static String selection() {
    return "{\"sessionId\":\"" + SESSION + "\",\"provider\":\"ollama\",\"model\":"
        + AgentClient.jsonString(selected.get()) + "}";
  }
  private static void click(JaineChatPanel panel, String name) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, name)).doClick(); } catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }
  private static void waitFor(JaineChatPanel panel, String fieldName, String text) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<String> value = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try {
          Object f = field(panel, fieldName);
          value.set(f instanceof JLabel label ? label.getText() : ((JTextArea) f).getText());
        } catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (value.get().contains(text)) return;
      Thread.sleep(20);
    }
    throw new AssertionError(fieldName + " saknar " + text);
  }
  private static void waitReady(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> value = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { value.set(((JButton) field(panel, "chooseModel")).isEnabled()); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (value.get()) return;
      Thread.sleep(20);
    }
    throw new AssertionError("UI is busy");
  }

  @Test
  void providerSessionUsesTheSameChatApi() throws Exception {
    String repoId = "11111111-1111-4111-8111-111111111111";
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> repoId;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener", "removeRepositoryStateListener" -> null;
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicReference<String> chatBody = new AtomicReference<>();
    AtomicInteger loginGets = new AtomicInteger();
    AtomicBoolean expired = new AtomicBoolean();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath();
        if (path.equals("/health")) reply(e, 200, "{\"ok\":true}");
        else if (path.equals("/v1/providers")) reply(e, 200,
            "{\"providers\":[{\"id\":\"future\",\"enabled\":true,\"requiresLogin\":true}]}");
        else if (path.equals("/v1/providers/future/login"))
          reply(e, 200, e.getRequestMethod().equals("POST") ? "{\"status\":\"pending\"}"
              : loginGets.getAndIncrement() == 0 ? "{\"status\":\"not_started\"}" : "{\"status\":\"ready\"}");
        else if (path.equals("/v1/providers/future/models")) reply(e, 200,
            "{\"models\":[{\"id\":\"test-model\",\"name\":\"Test\",\"metadata\":{\"cost\":1.5}}]}");
        else if (path.equals("/v1/sessions")) reply(e, 201,
            "{\"sessionId\":\"provider-session\",\"provider\":\"future\",\"model\":\"test-model\"}");
        else if (path.equals("/v1/chat")) {
          chatBody.set(new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
          if (expired.get()) reply(e, 409, "{\"sessionId\":\"provider-session\",\"reply\":\"\",\"toolsUsed\":[],"
              + "\"error\":\"Provider session unavailable\"}");
          else reply(e, 200, "{\"sessionId\":\"provider-session\",\"reply\":\"Klart\",\"toolsUsed\":[],\"error\":null}");
        } else if (path.equals("/v1/session/model")) reply(e, 200,
            "{\"sessionId\":\"provider-session\",\"provider\":\"future\",\"model\":\"test-model\"}");
        else reply(e, 404, "{}");
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    String previousToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    AtomicReference<JaineChatPanel> ref = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> ref.set(new JaineChatPanel(store, (panel, options, initial) -> options[0])));
      JaineChatPanel panel = ref.get();
      click(panel, "newProviderSession");
      waitFor(panel, "modelLabel", "future / test-model");
      waitFor(panel, "history", "\"cost\" : 1.5");
      SwingUtilities.invokeAndWait(() -> {
        try { ((JTextField) field(panel, "input")).setText("hej"); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      click(panel, "send");
      waitFor(panel, "history", "Klart");
      check(chatBody.get().contains("\"expectedProvider\":\"future\""), "Provider missing in chat");
      // A rejected session must never be continued silently on another provider.
      expired.set(true);
      for (String message : new String[]{"efter utgång", "igen"}) {
        waitReady(panel);
        chatBody.set(null);
        SwingUtilities.invokeAndWait(() -> {
          try {
            ((JTextArea) field(panel, "history")).setText("");
            ((JTextField) field(panel, "input")).setText(message);
          } catch (Exception ex) { throw new RuntimeException(ex); }
        });
        click(panel, "send");
        waitFor(panel, "history", "Sessionen kan inte användas");
        check(chatBody.get().contains("\"expectedProvider\":\"future\""), "Provider lost after 409");
        check(chatBody.get().contains("\"sessionId\":\"provider-session\""), "Session switched silently");
      }
    } finally {
      if (ref.get() != null) SwingUtilities.invokeAndWait(ref.get()::dispose);
      server.stop(0);
      restoreProperty("jaine.agent.baseUrl", previousUrl);
      restoreProperty("jaine.agent.token", previousToken);
    }
  }

  @Test
  void sessionModelUiAgainstSyntheticAgent() throws Exception {
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> "11111111-1111-4111-8111-111111111111";
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/health", e -> { try { reply(e, 200, "{\"ok\":true}"); } catch (Exception x) { throw new RuntimeException(x); } });
    server.createContext("/v1", e -> {
      try {
        check(("Bearer " + TOKEN).equals(e.getRequestHeaders().getFirst("Authorization")), "Token missing");
        String path = e.getRequestURI().getPath();
        if (path.equals("/v1/chat")) {
          reply(e, 200, "{\"sessionId\":\"session-1\",\"reply\":\"ok\",\"toolsUsed\":[],\"error\":null}");
        } else if (path.equals("/v1/providers")) {
          providerGets.incrementAndGet();
          CountDownLatch b = blocked.get();
          if (b != null) { b.countDown(); check(release.get().await(5, TimeUnit.SECONDS), "Latch timeout"); }
          String status = provider.get();
          reply(e, 200, "{\"providers\":[{\"id\":\"ollama\",\"enabled\":" + !status.equals("disabled")
              + ",\"status\":\"" + (status.equals("disabled") ? "not_checked" : status)
              + "\",\"models\":" + (status.equals("reachable") ? "[\"initial\",\"new\\u002dmodel\"]" : "null") + "}]}");
        } else if (path.equals("/v1/session/model")) {
          if (e.getRequestMethod().equals("GET")) {
            check(e.getRequestURI().getRawQuery().equals("sessionId=session-1"), "Wrong session query");
            if (reads.incrementAndGet() == 1) {
              readStarted.countDown();
              check(releaseRead.await(5, TimeUnit.SECONDS), "Read latch timeout");
            }
            reply(e, readStatus.get(), readStatus.get() == 200 ? selection() : "{\"error\":\"session missing\"}");
          } else {
            posts.incrementAndGet();
            String body = new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
            check(body.contains("\"sessionId\":\"session-1\"") && body.contains("\"provider\":\"ollama\"")
                && body.contains("\"model\":\"new-model\""), "Wrong model request");
            if ((postStatus.get() == 200 && !ackOnly.get()) || postStatus.get() == 503) selected.set("new-model");
            reply(e, postStatus.get(), postStatus.get() == 200
                ? "{\"sessionId\":\"session-1\",\"provider\":\"ollama\",\"model\":\"new-model\"}"
                : "{\"error\":\"" + TOKEN + "\"}");
          }
        } else reply(e, 404, "{}");
      } catch (Exception x) { throw new RuntimeException(x); }
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    String previousToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    AtomicReference<JaineChatPanel> ref = new AtomicReference<>();
    AtomicInteger dialogs = new AtomicInteger();
    try {
      SwingUtilities.invokeAndWait(() -> ref.set(new JaineChatPanel(store, (panel, models, initial) -> {
        check(SwingUtilities.isEventDispatchThread(), "Dialog outside the EDT");
        dialogs.incrementAndGet(); return "new-model";
      })));
      JaineChatPanel panel = ref.get();
      click(panel, "chooseModel");
      check(providerGets.get() == 0 && posts.get() == 0, "Provider or session changed before chat");
      SwingUtilities.invokeAndWait(() -> {
        try { ((JTextField) field(panel, "input")).setText("hej"); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      click(panel, "send");
      check(readStarted.await(5, TimeUnit.SECONDS), "Model read did not start");
      waitFor(panel, "history", "JAIne:\nok");
      waitReady(panel);
      releaseRead.countDown();
      waitFor(panel, "modelLabel", "initial");

      provider.set("disabled"); click(panel, "chooseModel"); waitFor(panel, "history", "inte aktiv"); waitReady(panel);
      provider.set("unavailable"); click(panel, "chooseModel"); waitFor(panel, "history", "inte tillgänglig"); waitReady(panel);
      check(dialogs.get() == 0 && posts.get() == 0, "Inactive provider was changed");

      provider.set("reachable"); click(panel, "chooseModel"); waitFor(panel, "modelLabel", "new-model"); waitReady(panel);
      check(posts.get() == 1, "Choice was not sent");
      selected.set("initial"); postStatus.set(400);
      click(panel, "chooseModel"); waitFor(panel, "history", "avvisades (HTTP 400)"); waitFor(panel, "modelLabel", "initial"); waitReady(panel);
      check(!((JTextArea) field(panel, "history")).getText().contains(TOKEN), "Token leaked");
      postStatus.set(503); click(panel, "chooseModel"); waitFor(panel, "history", "utgång är okänd"); waitFor(panel, "modelLabel", "new-model"); waitReady(panel);

      selected.set("initial"); postStatus.set(200); ackOnly.set(true);
      click(panel, "chooseModel"); waitFor(panel, "history", "skiljer sig från det begärda valet");
      waitFor(panel, "modelLabel", "initial"); waitReady(panel);
      readStatus.set(404); click(panel, "chooseModel"); waitFor(panel, "history", "Sessionen finns inte längre");
      waitFor(panel, "modelLabel", "okänd"); waitReady(panel);
      check(posts.get() == 4, "Expired session was created through model choice");
      readStatus.set(200);

      CountDownLatch b = new CountDownLatch(1), r = new CountDownLatch(1);
      blocked.set(b); release.set(r);
      click(panel, "chooseModel"); check(b.await(5, TimeUnit.SECONDS), "Provider call did not start");
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      r.countDown(); waitFor(panel, "modelLabel", "ingen session"); waitReady(panel);
      check(posts.get() == 4, "Stale choice sent after workspace switch");
    } finally {
      if (release.get() != null) release.get().countDown();
      releaseRead.countDown();
      if (ref.get() != null) SwingUtilities.invokeAndWait(ref.get()::dispose);
      server.stop(0);
      restoreProperty("jaine.agent.baseUrl", previousUrl);
      restoreProperty("jaine.agent.token", previousToken);
    }
  }

  private static void restoreProperty(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }
}
