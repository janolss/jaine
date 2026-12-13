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

  private static void setDraft(JaineChatPanel panel, String message) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JTextField) field(panel, "input")).setText(message); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }

  private static String draft(JaineChatPanel panel) throws Exception {
    AtomicReference<String> text = new AtomicReference<>();
    SwingUtilities.invokeAndWait(() -> {
      try { text.set(((JTextField) field(panel, "input")).getText()); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
    return text.get();
  }

  private static void sendDraft(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, "send")).doClick(); }
      catch (Exception ex) { throw new RuntimeException(ex); }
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
    throw new AssertionError("Message not shown: " + text);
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
    throw new AssertionError("Request did not complete");
  }

  private static String history(JaineChatPanel panel) throws Exception {
    AtomicReference<String> text = new AtomicReference<>();
    SwingUtilities.invokeAndWait(() -> {
      try {
        text.set(((JTextArea) field(panel, "history")).getText());
      } catch (Exception ex) {
        throw new RuntimeException(ex);
      }
    });
    return text.get();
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
    CountDownLatch silentBlocked = new CountDownLatch(1);
    CountDownLatch silentRelease = new CountDownLatch(1);
    CountDownLatch queuedBlocked = new CountDownLatch(1);
    CountDownLatch queuedRelease = new CountDownLatch(1);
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
      if (body.contains("tyst race")) {
        silentBlocked.countDown();
        try {
          if (!silentRelease.await(5, TimeUnit.SECONDS)) throw new IllegalStateException("timeout");
        } catch (InterruptedException ex) {
          Thread.currentThread().interrupt();
          throw new IllegalStateException(ex);
        }
      }
      if (body.contains("köat svar")) {
        queuedBlocked.countDown();
        try {
          if (!queuedRelease.await(5, TimeUnit.SECONDS)) throw new IllegalStateException("timeout");
        } catch (InterruptedException ex) {
          Thread.currentThread().interrupt();
          throw new IllegalStateException(ex);
        }
      }
      String answer = body.contains("vänta") || body.contains("tyst race") || body.contains("köat svar")
          ? "SENT GAMMALT SVAR" : "Klart";
      byte[] reply = ("{\"sessionId\":\"session-1\",\"reply\":\"" + answer + "\",\"toolsUsed\":[],\"error\":null}")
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
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Request sent without an active repository");

      active.set(repository("inte-ett-uuid", "Ogiltigt"));
      send(panel, "ogiltigt repo");
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Request sent with invalid UUID");

      active.set(repository(A, "Repo A"));
      listener.get().repositoryOpened(active.get(), null);
      SwingUtilities.invokeAndWait(() -> {});
      send(panel, "första");
      String first = requests.poll(5, TimeUnit.SECONDS);
      check(first != null && first.contains(A) && first.contains("Repo A"), "Wrong first repository");
      waitFor(panel, "JAIne:\nKlart");

      send(panel, "följdfråga");
      String followup = requests.poll(5, TimeUnit.SECONDS);
      check(followup != null && followup.contains("\"sessionId\":\"session-1\""), "Session was not reused");
      waitUntilReady(panel);
      check(history(panel).contains("första") && history(panel).contains("följdfråga"), "Messages in the same session disappeared");
      setDraft(panel, "utkast från workspace A");
      listener.get().workspaceOpened(null);
      SwingUtilities.invokeAndWait(() -> {});
      check(!history(panel).contains("första") && !history(panel).contains("Klart"), "Workspace switch did not clear the chat");
      check(draft(panel).isEmpty(), "Workspace switch did not clear the draft");
      sendDraft(panel);
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Draft sent after workspace switch");
      send(panel, "nytt workspace");
      String workspace = requests.poll(5, TimeUnit.SECONDS);
      check(workspace != null && workspace.contains(A) && !workspace.contains("\"sessionId\""), "Old session used after workspace switch");
      waitUntilReady(panel);

      setDraft(panel, "utkast från repo A");
      listener.get().repositoryClosing(active.get(), null);
      SwingUtilities.invokeAndWait(() -> {});
      check(!history(panel).contains("nytt workspace"), "Closing did not clear the chat");
      check(draft(panel).isEmpty(), "Closing did not clear the draft");
      send(panel, "stänger");
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Request sent while the repository was closing");
      active.set(repository(B, "Repo B"));
      listener.get().repositoryOpened(active.get(), null);
      SwingUtilities.invokeAndWait(() -> {});
      check(draft(panel).isEmpty(), "Opening a repository did not clear the draft");
      check(((JLabel) field(panel, "contextLabel")).getText().contains(B), "Header does not show the active repository");
      send(panel, "andra");
      String second = requests.poll(5, TimeUnit.SECONDS);
      check(second != null && second.contains(B) && second.contains("Repo B"), "Wrong second repository");
      check(!second.contains("\"sessionId\""), "Old session used after repository switch");
      waitUntilReady(panel);
      check(!history(panel).contains("stänger") && !history(panel).contains("nytt workspace"), "Old text left after repository switch");

      send(panel, "vänta");
      check(blocked.await(5, TimeUnit.SECONDS), "Request did not start");
      check(requests.poll(5, TimeUnit.SECONDS) != null, "Delayed request missing");
      listener.get().repositoryClosing(active.get(), null);
      active.set(repository(A, "Repo A"));
      listener.get().repositoryOpened(active.get(), null);
      release.countDown();
      waitFor(panel, "Svaret visas inte");
      String afterRace = history(panel);
      check(!afterRace.contains("andra") && !afterRace.contains("vänta") && !afterRace.contains("SENT GAMMALT SVAR"),
          "Old request or late reply shown in new context");
      waitUntilReady(panel);

      send(panel, "efter byte");
      String afterSwitch = requests.poll(5, TimeUnit.SECONDS);
      check(afterSwitch != null && afterSwitch.contains(A) && !afterSwitch.contains("\"sessionId\""),
          "Old session reused after late reply");
      waitUntilReady(panel);
      setDraft(panel, "utkast i samma repo");
      SwingUtilities.invokeAndWait(() -> {
        try { ((JButton) field(panel, "newSession")).doClick(); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      check(!history(panel).contains("efter byte") && history(panel).contains("Chatten är tömd."), "New session did not clear the chat");
      check(draft(panel).equals("utkast i samma repo"), "New session changed the draft without a context switch");

      send(panel, "före tyst byte");
      check(requests.poll(5, TimeUnit.SECONDS) != null, "Request missing");
      waitUntilReady(panel);
      setDraft(panel, "gammalt utkast vid tyst byte");
      active.set(repository(B, "Repo B"));
      sendDraft(panel);
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Old draft sent on silent repository switch");
      check(draft(panel).isEmpty() && !history(panel).contains("före tyst byte"),
          "Silent repository switch did not clear history and draft");
      check(history(panel).contains("Meddelandet skickades inte"), "Aborted send was not reported");
      send(panel, "efter tyst byte");
      String silentSwitch = requests.poll(5, TimeUnit.SECONDS);
      check(silentSwitch != null && silentSwitch.contains(B) && !silentSwitch.contains("\"sessionId\""),
          "Silent repository switch reused the session");
      waitUntilReady(panel);
      check(!history(panel).contains("före tyst byte") && history(panel).contains("efter tyst byte"),
          "Silent repository switch kept old text");

      CountDownLatch edtBlocked = new CountDownLatch(1);
      CountDownLatch proceed = new CountDownLatch(1);
      setDraft(panel, "utkast före köad reset");
      SwingUtilities.invokeLater(() -> {
        edtBlocked.countDown();
        try {
          if (!proceed.await(5, TimeUnit.SECONDS)) throw new IllegalStateException("timeout");
          ((JButton) field(panel, "send")).doClick();
        } catch (Exception ex) { throw new RuntimeException(ex); }
      });
      check(edtBlocked.await(5, TimeUnit.SECONDS), "EDT was not blocked");
      listener.get().workspaceOpened(null);
      proceed.countDown();
      SwingUtilities.invokeAndWait(() -> {});
      check(requests.poll(200, TimeUnit.MILLISECONDS) == null, "Queued reset sent the old draft");
      check(draft(panel).isEmpty(), "Queued reset did not clear the draft");
      send(panel, "ny tur efter köad reset");
      String queued = requests.poll(5, TimeUnit.SECONDS);
      check(queued != null && !queued.contains("\"sessionId\""), "Queued reset reused the session");
      waitUntilReady(panel);
      check(history(panel).contains("ny tur efter köad reset") && !history(panel).contains("efter tyst byte"),
          "Queued reset removed the new message or kept old text");

      send(panel, "tyst race");
      check(silentBlocked.await(5, TimeUnit.SECONDS), "Delayed request did not start");
      check(requests.poll(5, TimeUnit.SECONDS) != null, "Delayed request missing");
      active.set(repository(A, "Repo A"));
      silentRelease.countDown();
      waitFor(panel, "Svaret visas inte");
      String silentRace = history(panel);
      check(!silentRace.contains("tyst race") && !silentRace.contains("ny tur efter köad reset")
          && !silentRace.contains("SENT GAMMALT SVAR"), "Silent switch with late reply kept old chat");

      send(panel, "köat svar");
      check(queuedBlocked.await(5, TimeUnit.SECONDS), "Delayed request did not start");
      check(requests.poll(5, TimeUnit.SECONDS) != null, "Delayed request missing");
      CountDownLatch holdEdt = new CountDownLatch(1);
      CountDownLatch releaseEdt = new CountDownLatch(1);
      SwingUtilities.invokeLater(() -> {
        holdEdt.countDown();
        try {
          if (!releaseEdt.await(5, TimeUnit.SECONDS)) throw new IllegalStateException("timeout");
        } catch (InterruptedException ex) { Thread.currentThread().interrupt(); }
      });
      check(holdEdt.await(5, TimeUnit.SECONDS), "EDT was not blocked");
      queuedRelease.countDown();
      var queue = java.awt.Toolkit.getDefaultToolkit().getSystemEventQueue();
      for (int i = 0; i < 100 && queue.peekEvent() == null; i++) Thread.sleep(25);
      check(queue.peekEvent() != null, "Reply was not queued on the EDT");
      listener.get().workspaceOpened(null);
      releaseEdt.countDown();
      waitFor(panel, "Svaret visas inte");
      check(!history(panel).contains("köat svar") && !history(panel).contains("SENT GAMMALT SVAR"),
          "A queued reply was shown after a workspace switch with the same repository");
      SwingUtilities.invokeAndWait(panel::dispose);
      check(listener.get() == null, "Listener was not removed");
    } finally {
      release.countDown();
      silentRelease.countDown();
      queuedRelease.countDown();
      if (panelRef.get() != null && listener.get() != null) {
        SwingUtilities.invokeAndWait(panelRef.get()::dispose);
      }
      server.stop(0);
      if (previousUrl == null) System.clearProperty("jaine.agent.baseUrl");
      else System.setProperty("jaine.agent.baseUrl", previousUrl);
    }
  }
}
