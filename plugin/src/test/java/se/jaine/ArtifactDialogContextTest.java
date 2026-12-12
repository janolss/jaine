package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.awt.SecondaryLoop;
import java.awt.Toolkit;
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
import javax.swing.JPanel;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class ArtifactDialogContextTest {
  private static final String A = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String B = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  private static final String REV = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

  private static void setField(Object object, String name, Object value) throws Exception {
    Field field = object.getClass().getDeclaredField(name);
    field.setAccessible(true);
    field.set(object, value);
  }

  private static MTRepository repo(String id) {
    return (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[] {MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> id;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
  }

  private static final class ModalArtifactDialog implements JaineChatPanel.ArtifactDialog {
    final int stage;
    final CountDownLatch opened = new CountDownLatch(1);
    final CountDownLatch closed = new CountDownLatch(1);
    final AtomicReference<String> visible = new AtomicReference<>();
    final AtomicInteger choices = new AtomicInteger();
    final AtomicInteger displays = new AtomicInteger();
    Runnable onClose = () -> {};
    private SecondaryLoop loop;

    ModalArtifactDialog(int stage) { this.stage = stage; }

    private void block(String value) {
      assertTrue(SwingUtilities.isEventDispatchThread());
      loop = Toolkit.getDefaultToolkit().getSystemEventQueue().createSecondaryLoop();
      visible.set(value);
      opened.countDown();
      assertTrue(loop.enter());
      loop = null;
    }

    public Object choose(JPanel panel, String message, Object[] options) {
      int choice = choices.incrementAndGet();
      if (stage == choice) block(message);
      return options[0]; // Deliberately return a stale selection after close.
    }

    public void show(JPanel panel, AgentClient.Artifact artifact) {
      displays.incrementAndGet();
      if (stage == 3) block(artifact.text());
    }

    public void close() {
      assertTrue(SwingUtilities.isEventDispatchThread());
      if (loop != null) {
        visible.set(null);
        onClose.run();
        loop.exit();
        closed.countDown();
      }
    }
  }

  private static void click(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try {
        Field field = JaineChatPanel.class.getDeclaredField("browseArtifacts");
        field.setAccessible(true);
        ((JButton) field.get(panel)).doClick();
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }

  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try {
          Field field = JaineChatPanel.class.getDeclaredField("browseArtifacts");
          field.setAccessible(true);
          enabled.set(((JButton) field.get(panel)).isEnabled());
        } catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI remained busy");
  }

  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test void modalChoicesAndContentCloseOnContextChangeAndDispose() throws Exception {
    AtomicReference<MTRepository> active = new AtomicReference<>(repo(A));
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> active.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicInteger revisions = new AtomicInteger(), contents = new AtomicInteger();
    AtomicReference<CountDownLatch> started = new AtomicReference<>(), release = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    // The panel follows changes on its own; those requests are not part of what is counted here.
    server.createContext("/v1/changes", e -> { e.sendResponseHeaders(404, -1); e.close(); });
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath();
        String body;
        if (path.equals("/health")) body = "{}";
        else if (path.equals("/v1/session/project"))
          body = "{\"sessionId\":\"s\",\"projectId\":\"" + A + "\"}";
        else if (path.endsWith("/artifact-pages"))
          body = "{\"artifacts\":[{\"name\":\"STATE.md\",\"revision\":\"" + REV + "\"}],\"next_cursor\":null}";
        else if (path.endsWith("/revisions")) {
          revisions.incrementAndGet();
          body = "{\"revisions\":[\"" + REV + "\"],\"next_cursor\":null}";
        } else {
          contents.incrementAndGet();
          if (started.get() != null) {
            started.get().countDown();
            release.get().await(5, TimeUnit.SECONDS);
          }
          body = "{\"version\":1,\"project_id\":\"" + A + "\",\"name\":\"STATE.md\","
              + "\"revision\":\"" + REV + "\",\"text\":\"synthetic private\"}";
        }
        byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    String url = "http://127.0.0.1:" + server.getAddress().getPort();
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    try {
      for (int stage = 1; stage <= 3; stage++) {
        for (int change = 0; change < 7; change++) {
          active.set(repo(A));
          System.setProperty("jaine.agent.baseUrl", url);
          System.setProperty("jaine.agent.token", "synthetic-token");
          ModalArtifactDialog dialog = new ModalArtifactDialog(stage);
          if (change == 3) dialog.onClose = () -> System.setProperty("jaine.agent.token", "synthetic-token");
          SwingUtilities.invokeAndWait(() -> {
            panel.set(new JaineChatPanel(store, (p, m, i) -> null, (p, m, o, i) -> null,
                (p, retry) -> null, p -> false, dialog));
            try {
              setField(panel.get(), "sessionId", "s");
              setField(panel.get(), "sessionRepositoryId", A);
            } catch (Exception ex) { throw new RuntimeException(ex); }
          });
          int beforeRevisions = revisions.get(), beforeContents = contents.get();
          click(panel.get());
          assertTrue(dialog.opened.await(5, TimeUnit.SECONDS));
          assertNotNull(dialog.visible.get());
          switch (change) {
            case 0 -> { active.set(repo(B)); listener.get().repositoryOpened(active.get(), null); }
            case 1 -> listener.get().workspaceOpened(null);
            case 2 -> active.set(repo(B)); // No event: the guard must detect this.
            case 3 -> System.setProperty("jaine.agent.token", "other-token");
            case 4 -> System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
            case 5 -> panel.get().dispose(); // Exercise off-EDT disposal.
            case 6 -> SwingUtilities.invokeAndWait(() -> {
              try { listener.get().repositoryClosing(null, null); }
              catch (Exception ex) { throw new RuntimeException(ex); }
            });
            default -> throw new AssertionError();
          }
          assertTrue(dialog.closed.await(5, TimeUnit.SECONDS));
          assertNull(dialog.visible.get());
          ready(panel.get());
          assertEquals(stage >= 2 ? 1 : 0, revisions.get() - beforeRevisions);
          assertEquals(stage == 3 ? 1 : 0, contents.get() - beforeContents);
          assertEquals(stage == 3 ? 1 : 0, dialog.displays.get());
          SwingUtilities.invokeAndWait(panel.get()::dispose);
        }
      }

      active.set(repo(A));
      System.setProperty("jaine.agent.baseUrl", url);
      System.setProperty("jaine.agent.token", "synthetic-token");
      ModalArtifactDialog dialog = new ModalArtifactDialog(0);
      SwingUtilities.invokeAndWait(() -> {
        panel.set(new JaineChatPanel(store, (p, m, i) -> null, (p, m, o, i) -> null,
            (p, retry) -> null, p -> false, dialog));
        try {
          setField(panel.get(), "sessionId", "s");
          setField(panel.get(), "sessionRepositoryId", A);
        } catch (Exception ex) { throw new RuntimeException(ex); }
      });
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      click(panel.get());
      assertTrue(started.get().await(5, TimeUnit.SECONDS));
      System.setProperty("jaine.agent.token", "other-token");
      release.get().countDown();
      ready(panel.get());
      assertEquals(0, dialog.displays.get());
    } finally {
      if (release.get() != null) release.get().countDown();
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0);
      executor.shutdownNow();
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }
}
