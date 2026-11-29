package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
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

public final class RepositoryContextTest {
  private static final String A = "11111111-1111-4111-8111-111111111111";
  private static final String B = "22222222-2222-4222-8222-222222222222";

  private static Object field(Object object, String name) throws Exception {
    Field field = object.getClass().getDeclaredField(name);
    field.setAccessible(true);
    return field.get(object);
  }

  private static void check(boolean value, String message) {
    if (!value) throw new AssertionError(message);
  }

  private static MTRepository repository(String id, String title) {
    return (MTRepository) Proxy.newProxyInstance(
        MTRepository.class.getClassLoader(), new Class<?>[] {MTRepository.class},
        (proxy, method, args) -> switch (method.getName()) {
          case "getUUID" -> id;
          case "getTitle" -> title;
          default -> throw new UnsupportedOperationException(method.getName());
        });
  }

  private static void send(JaineChatPanel panel, String message) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try {
        ((JTextField) field(panel, "input")).setText(message);
        ((JButton) field(panel, "send")).doClick();
      } catch (Exception ex) {
        throw new RuntimeException(ex);
      }
    });
  }

  private static void waitFor(JaineChatPanel panel, String text) throws Exception {
    for (int i = 0; i < 200; i++) {
      AtomicReference<String> history = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try {
          history.set(((JTextArea) field(panel, "history")).getText());
        } catch (Exception ex) {
          throw new RuntimeException(ex);
        }
      });
      if (history.get().contains(text)) return;
      Thread.sleep(25);
    }
    throw new AssertionError("Meddelandet visades inte: " + text);
  }

  private static void waitUntilReady(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 200; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try {
          enabled.set(((JButton) field(panel, "send")).isEnabled());
        } catch (Exception ex) {
          throw new RuntimeException(ex);
        }
      });
      if (enabled.get()) return;
      Thread.sleep(25);
    }
    throw new AssertionError("Förfrågan slutfördes inte");
  }

  @Test
  void repositoryContextAgainstSyntheticAgent() throws Exception {
    AtomicReference<MTRepository> active = new AtomicReference<>();
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTStore store = (MTStore) Proxy.newProxyInstance(
        MTStore.class.getClassLoader(), new Class<?>[] {MTStore.class},
        (proxy, method, values) -> switch (method.getName()) {
          case "getCurrentRepository" -> active.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) values[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(method.getName());
        });
    LinkedBlockingQueue<String> requests = new LinkedBlockingQueue<>();
    CountDownLatch blocked = new CountDownLatch(1);
    CountDownLatch release = new CountDownLatch(1);
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/health", exchange -> {
      byte[] body = "{\"ok\":true}".getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(200, body.length);
      exchange.getResponseBody().write(body);
      exchange.close();
    });
    server.createContext("/v1/chat", exchange -> {
      String body = new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
      requests.add(body);
      if (body.contains("vänta")) {
        blocked.countDown();
        try {
          if (!release.await(5, TimeUnit.SECONDS)) throw new IllegalStateException("timeout");
        } catch (InterruptedException ex) {
          Thread.currentThread().interrupt();
          throw new IllegalStateException(ex);
        }
      }
      byte[] reply = "{\"sessionId\":\"session-1\",\"reply\":\"Klart\",\"toolsUsed\":[],\"error\":null}"
          .getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(200, reply.length);
      exchange.getResponseBody().write(reply);
      exchange.close();
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    AtomicReference<JaineChatPanel> panelRef = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> panelRef.set(new JaineChatPanel(store)));
      JaineChatPanel panel = panelRef.get();
      send(panel, "utan repo");
      waitFor(panel, "inget aktivt repo med giltigt UUID");
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Begäran skickades utan aktivt repo");

      active.set(repository("inte-ett-uuid", "Ogiltigt"));
      send(panel, "ogiltigt repo");
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Begäran skickades med ogiltigt UUID");

      active.set(repository(A, "Repo A"));
      listener.get().repositoryOpened(active.get(), null);
      SwingUtilities.invokeAndWait(() -> {});
      send(panel, "första");
      String first = requests.poll(5, TimeUnit.SECONDS);
      check(first != null && first.contains(A) && first.contains("Repo A"), "Fel första repo");
      waitFor(panel, "JAIne:\nKlart");

      send(panel, "följdfråga");
      String followup = requests.poll(5, TimeUnit.SECONDS);
      check(followup != null && followup.contains("\"sessionId\":\"session-1\""), "Sessionen återanvändes inte");
      waitUntilReady(panel);
      listener.get().workspaceOpened(null);
      SwingUtilities.invokeAndWait(() -> {});
      send(panel, "nytt workspace");
      String workspace = requests.poll(5, TimeUnit.SECONDS);
      check(workspace != null && workspace.contains(A) && !workspace.contains("\"sessionId\""), "Gammal session användes efter workspacebyte");
      waitUntilReady(panel);

      listener.get().repositoryClosing(active.get(), null);
      send(panel, "stänger");
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Begäran skickades medan repot stängs");
      active.set(repository(B, "Repo B"));
      listener.get().repositoryOpened(active.get(), null);
      SwingUtilities.invokeAndWait(() -> {});
      check(((JLabel) field(panel, "contextLabel")).getText().contains(B), "Headern visar inte aktivt repo");
      send(panel, "andra");
      String second = requests.poll(5, TimeUnit.SECONDS);
      check(second != null && second.contains(B) && second.contains("Repo B"), "Fel andra repo");
      check(!second.contains("\"sessionId\""), "Gammal session användes efter repobyte");
      waitUntilReady(panel);

      send(panel, "vänta");
      check(blocked.await(5, TimeUnit.SECONDS), "Förfrågan startade inte");
      listener.get().repositoryClosing(active.get(), null);
      active.set(repository(A, "Repo A"));
      listener.get().repositoryOpened(active.get(), null);
      release.countDown();
      waitFor(panel, "Svaret visas inte");
      SwingUtilities.invokeAndWait(panel::dispose);
      check(listener.get() == null, "Lyssnaren togs inte bort");
    } finally {
      release.countDown();
      if (panelRef.get() != null && listener.get() != null) {
        SwingUtilities.invokeAndWait(panelRef.get()::dispose);
      }
      server.stop(0);
      if (previousUrl == null) System.clearProperty("jaine.agent.baseUrl");
      else System.setProperty("jaine.agent.baseUrl", previousUrl);
    }
  }
}
