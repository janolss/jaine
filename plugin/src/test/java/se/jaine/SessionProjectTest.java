package se.jaine;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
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

import static org.junit.jupiter.api.Assertions.*;

public final class SessionProjectTest {
  private static final String A = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String B = "22222222-2222-4222-8222-222222222222";
  private static final String TOKEN = "synthetic-token";
  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
  }
  private static void reply(HttpExchange e, int status, String body) throws Exception {
    byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
    e.sendResponseHeaders(status, bytes.length); e.getResponseBody().write(bytes); e.close();
  }
  private static void click(JaineChatPanel panel, String name) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, name)).doClick(); } catch (Exception e) { throw new RuntimeException(e); }
    });
  }
  private static void waitFor(JaineChatPanel panel, String fieldName, String text) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<String> value = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try {
          Object f = field(panel, fieldName);
          value.set(f instanceof JLabel label ? label.getText() : ((JTextArea) f).getText());
        } catch (Exception e) { throw new RuntimeException(e); }
      });
      if (value.get().contains(text)) return;
      Thread.sleep(20);
    }
    fail(fieldName + " saknar " + text);
  }
  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "chooseProject")).isEnabled()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI är upptaget");
  }
  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test
  void clientValidatesProjectResponses() throws Exception {
    AtomicReference<String> response = new AtomicReference<>();
    AtomicReference<String> query = new AtomicReference<>();
    AtomicReference<String> body = new AtomicReference<>();
    AtomicInteger status = new AtomicInteger(200);
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1", e -> {
      try {
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        query.set(e.getRequestURI().getRawQuery());
        body.set(new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
        reply(e, status.get(), response.get());
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      response.set("{\"projects\":[{\"version\":1,\"id\":\"" + A + "\",\"definition\":{\"name\":\"Å\\\"b\"}}]}");
      assertEquals("Å\"b", client.projects().get(0).name());
      response.set("{\"sessionId\":\"a +/?\",\"projectId\":null}");
      assertNull(client.readProject("a +/?"));
      assertEquals("sessionId=a+%2B%2F%3F", query.get());
      response.set("{\"sessionId\":\"a +/?\",\"projectId\":\"" + A + "\"}");
      assertEquals(A, client.bindProject("a +/?", A));
      assertTrue(body.get().contains("\"projectId\":\"" + A + "\""));
      for (String invalid : new String[]{"{}", "{\"sessionId\":\"other\",\"projectId\":null}",
          "{\"sessionId\":\"a +/?\",\"projectId\":\"NOT-A-UUID\"}",
          "{\"sessionId\":\"a +/?\",\"projectId\":null,\"projectId\":null}",
          "{\"sessionId\":\"a +/?\",\"projectId\":null} {}"}) {
        response.set(invalid);
        assertThrows(java.io.IOException.class, () -> client.readProject("a +/?"));
      }
      for (String invalid : new String[]{"{}", "{\"projects\":[{\"version\":1,\"id\":\"" + A.toUpperCase()
          + "\",\"definition\":{\"name\":\"a\"}}]}", "{\"projects\":[{\"version\":1,\"id\":\"" + A
          + "\",\"definition\":{\"name\":\"a\"}},{\"version\":1,\"id\":\"" + A
          + "\",\"definition\":{\"name\":\"b\"}}]}"}) {
        response.set(invalid);
        assertThrows(java.io.IOException.class, client::projects);
      }
      status.set(503); response.set("{\"error\":\"" + TOKEN + "\"}");
      AgentClient.ApiException error = assertThrows(AgentClient.ApiException.class, client::projects);
      assertEquals(503, error.status()); assertFalse(error.getMessage().contains(TOKEN));
    } finally {
      server.stop(0); restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }

  @Test
  void projectUiRecoversAndDiscardsStaleResponses() throws Exception {
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> A; case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicReference<String> bound = new AtomicReference<>();
    AtomicReference<String> desired = new AtomicReference<>(A);
    AtomicInteger posts = new AtomicInteger(), readStatus = new AtomicInteger(200), listStatus = new AtomicInteger(200);
    AtomicInteger postStatus = new AtomicInteger(503);
    AtomicReference<String> postMode = new AtomicReference<>("commit");
    AtomicReference<CountDownLatch> blocked = new AtomicReference<>(), release = new AtomicReference<>();
    AtomicReference<CountDownLatch> postStarted = new AtomicReference<>(), releasePost = new AtomicReference<>();
    CountDownLatch firstReadStarted = new CountDownLatch(1), releaseFirstRead = new CountDownLatch(1);
    AtomicInteger reads = new AtomicInteger();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath();
        if (path.equals("/health")) { reply(e, 200, "{\"ok\":true}"); return; }
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        if (path.equals("/v1/chat")) {
          reply(e, 200, "{\"sessionId\":\"s1\",\"reply\":\"ok\",\"toolsUsed\":[],\"error\":null}");
        } else if (path.equals("/v1/session/model")) {
          reply(e, 200, "{\"sessionId\":\"s1\",\"provider\":null,\"model\":null}");
        } else if (path.equals("/v1/projects")) {
          CountDownLatch wait = blocked.get();
          if (wait != null) { wait.countDown(); assertTrue(release.get().await(5, TimeUnit.SECONDS)); }
          reply(e, listStatus.get(), "{\"projects\":[{\"version\":1,\"id\":\"" + A
              + "\",\"definition\":{\"name\":\"one\"}},{\"version\":1,\"id\":\"" + B
              + "\",\"definition\":{\"name\":\"two\"}}]}");
        } else if (path.equals("/v1/session/project")) {
          if (e.getRequestMethod().equals("POST")) {
            posts.incrementAndGet();
            String body = new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
            assertTrue(body.contains("\"sessionId\":\"s1\"") && body.contains("\"projectId\":\"" + A + "\""));
            if (postMode.get().equals("commit") || postMode.get().equals("read-fails")) bound.set(A);
            if (postMode.get().equals("conflict")) bound.set(B);
            if (postMode.get().equals("read-fails")) readStatus.set(503);
            if (postStarted.get() != null) {
              postStarted.get().countDown();
              assertTrue(releasePost.get().await(5, TimeUnit.SECONDS));
            }
            reply(e, postStatus.get(), "{\"error\":\"" + TOKEN + "\"}");
          } else {
            assertEquals("sessionId=s1", e.getRequestURI().getRawQuery());
            String snapshot = bound.get();
            if (reads.incrementAndGet() == 1) {
              firstReadStarted.countDown();
              assertTrue(releaseFirstRead.await(5, TimeUnit.SECONDS));
            }
            reply(e, readStatus.get(), "{\"sessionId\":\"s1\",\"projectId\":"
                + (snapshot == null ? "null" : AgentClient.jsonString(snapshot)) + "}");
          }
        } else reply(e, 404, "{}");
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    AtomicReference<JaineChatPanel> ref = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> ref.set(new JaineChatPanel(store, (p, m, i) -> null, (p, message, choices, initial) -> {
        assertTrue(SwingUtilities.isEventDispatchThread());
        assertTrue(message.contains("endast metadata") && message.contains("ändrar inte chatten")
            && message.contains("2c8-repot") && message.contains("behörigheter"), message);
        for (Object choice : choices) if (((AgentClient.Project) choice).id().equals(desired.get())) return choice;
        throw new AssertionError("Projekt saknas");
      })));
      JaineChatPanel panel = ref.get();
      click(panel, "chooseProject");
      assertEquals(0, posts.get());
      SwingUtilities.invokeAndWait(() -> {
        try { ((JTextField) field(panel, "input")).setText("hej"); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      click(panel, "send"); assertTrue(firstReadStarted.await(5, TimeUnit.SECONDS)); ready(panel);
      listStatus.set(503); click(panel, "chooseProject"); waitFor(panel, "history", "Kunde inte lista"); ready(panel);
      listStatus.set(200); click(panel, "chooseProject"); waitFor(panel, "projectLabel", A);
      waitFor(panel, "history", "bekräftats genom återläsning"); ready(panel);
      releaseFirstRead.countDown();
      Thread.sleep(100);
      SwingUtilities.invokeAndWait(() -> {});
      assertTrue(((JLabel) field(panel, "projectLabel")).getText().contains(A), "Gammalt svar ersatte kopplingen");
      assertEquals(1, posts.get()); assertFalse(((JTextArea) field(panel, "history")).getText().contains(TOKEN));
      desired.set(B); click(panel, "chooseProject"); waitFor(panel, "history", "kan inte kopplas om"); ready(panel);
      assertEquals(1, posts.get());
      readStatus.set(404); click(panel, "chooseProject"); waitFor(panel, "history", "Sessionen finns inte längre"); ready(panel);
      assertEquals(1, posts.get());
      readStatus.set(200); bound.set(null); desired.set(A); postMode.set("conflict"); postStatus.set(409);
      click(panel, "chooseProject"); waitFor(panel, "projectLabel", B); ready(panel);
      assertEquals(2, posts.get());
      bound.set(null); postMode.set("read-fails"); postStatus.set(503);
      click(panel, "chooseProject"); waitFor(panel, "projectLabel", "okänt");
      waitFor(panel, "history", "sessionens koppling kunde inte läsas"); ready(panel);
      assertEquals(3, posts.get());
      readStatus.set(200); bound.set(null);
      CountDownLatch started = new CountDownLatch(1), go = new CountDownLatch(1);
      blocked.set(started); release.set(go);
      click(panel, "chooseProject"); assertTrue(started.await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      go.countDown(); waitFor(panel, "projectLabel", "ingen session"); ready(panel);
      assertEquals(3, posts.get());
      blocked.set(null);
      SwingUtilities.invokeAndWait(() -> {
        try { ((JTextField) field(panel, "input")).setText("ny chatt"); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      click(panel, "send"); waitFor(panel, "projectLabel", "ingen koppling"); ready(panel);
      postMode.set("commit");
      CountDownLatch posting = new CountDownLatch(1), finishPost = new CountDownLatch(1);
      postStarted.set(posting); releasePost.set(finishPost);
      click(panel, "chooseProject"); assertTrue(posting.await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> {
        try { listener.get().repositoryClosing(null, null); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      finishPost.countDown(); waitFor(panel, "projectLabel", "ingen session"); ready(panel);
      assertEquals(4, posts.get());
      assertFalse(((JLabel) field(panel, "projectLabel")).getText().contains(A));
    } finally {
      releaseFirstRead.countDown();
      if (release.get() != null) release.get().countDown();
      if (releasePost.get() != null) releasePost.get().countDown();
      if (ref.get() != null) SwingUtilities.invokeAndWait(ref.get()::dispose);
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }
}
