package se.jaine;

import java.awt.BorderLayout;
import java.awt.FlowLayout;
import java.awt.Font;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import javax.swing.BorderFactory;
import javax.swing.JButton;
import javax.swing.JLabel;
import javax.swing.JPanel;
import javax.swing.JScrollPane;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import javax.swing.border.EmptyBorder;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTRepositoryHeader;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.MTWorkspaceHeader;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

/** Minimal Swing chat UI for JAIne PoC. */
public final class JaineChatPanel extends JPanel {

  private final AgentClient client = new AgentClient();
  private final JLabel status = new JLabel("…");
  private final JLabel contextLabel = new JLabel();
  private final JTextArea history = new JTextArea();
  private final JTextField input = new JTextField();
  private final JButton send = new JButton("Skicka");
  private final JButton newSession = new JButton("Ny session");
  private final AtomicBoolean busy = new AtomicBoolean(false);
  private final MTStore store;
  private final MTRepositoryStateListener repositoryListener;
  private volatile boolean repositoryClosing;
  private final AtomicLong contextGeneration = new AtomicLong();
  private boolean disposed;
  private String sessionRepositoryId;
  private String sessionId;

  public JaineChatPanel(MTStore store) {
    super(new BorderLayout(8, 8));
    this.store = java.util.Objects.requireNonNull(store, "MTStore saknas");
    repositoryListener = new MTRepositoryStateListener() {
      @Override
      public void repositoryOpened(MTRepositoryHeader repository, MTWorkspaceHeader workspace) {
        repositoryClosing = false;
        contextChanged();
      }

      @Override
      public void repositoryClosing(MTRepositoryHeader repository, MTWorkspaceHeader workspace) {
        repositoryClosing = true;
        contextChanged();
      }

      @Override
      public void workspaceOpened(MTWorkspaceHeader workspace) {
        contextChanged();
      }
    };
    setBorder(new EmptyBorder(8, 8, 8, 8));

    JPanel top = new JPanel(new BorderLayout());
    JLabel title = new JLabel("JAIne");
    title.setFont(title.getFont().deriveFont(Font.BOLD, 16f));
    top.add(title, BorderLayout.WEST);
    top.add(status, BorderLayout.EAST);
    contextLabel.setBorder(BorderFactory.createEmptyBorder(4, 0, 4, 0));
    store.addRepositoryStateListener(repositoryListener);
    refreshContextLabel();

    JPanel header = new JPanel(new BorderLayout());
    header.add(top, BorderLayout.NORTH);
    header.add(contextLabel, BorderLayout.SOUTH);

    history.setEditable(false);
    history.setLineWrap(true);
    history.setWrapStyleWord(true);
    history.setFont(new Font(Font.MONOSPACED, Font.PLAIN, 12));

    JPanel bottom = new JPanel(new BorderLayout(8, 0));
    bottom.add(input, BorderLayout.CENTER);
    JPanel buttons = new JPanel(new FlowLayout(FlowLayout.RIGHT, 4, 0));
    buttons.add(newSession);
    buttons.add(send);
    bottom.add(buttons, BorderLayout.EAST);

    add(header, BorderLayout.NORTH);
    add(new JScrollPane(history), BorderLayout.CENTER);
    add(bottom, BorderLayout.SOUTH);

    send.addActionListener(e -> sendMessage());
    input.addActionListener(e -> sendMessage());
    newSession.addActionListener(
        e -> {
          sessionId = null;
          history.setText("");
          appendSystem("Ny session.");
        });

    CompletableFuture.runAsync(
        () -> {
          boolean ok = client.healthOk();
          SwingUtilities.invokeLater(
              () -> status.setText(ok ? "agent: ansluten" : "agent: ej nåbar"));
        });
  }

  private void refreshContextLabel() {
    RepositoryContext context = currentRepository();
    contextLabel.setText(
        "Repo: "
            + (context == null ? "(inget aktivt repo)"
                : (context.name().isBlank() ? "(okänt namn)" : context.name()) + " [" + context.id() + "]")
            + "  |  Agent: "
            + JaineConfig.agentBaseUrl());
  }

  private record RepositoryContext(String id, String name) {}

  private RepositoryContext currentRepository() {
    if (repositoryClosing) {
      return null;
    }
    MTRepository repository = store.getCurrentRepository();
    if (repository == null) {
      return null;
    }
    String id = repository.getUUID();
    if (id == null) {
      return null;
    }
    try {
      if (!UUID.fromString(id).toString().equalsIgnoreCase(id)) {
        return null;
      }
    } catch (IllegalArgumentException ex) {
      return null;
    }
    String name = repository.getTitle();
    return new RepositoryContext(id, name == null ? "" : name);
  }

  private void contextChanged() {
    contextGeneration.incrementAndGet();
    SwingUtilities.invokeLater(() -> {
      if (!disposed) {
        sessionId = null;
        sessionRepositoryId = null;
        refreshContextLabel();
        appendSystem("Repo eller workspace har ändrats. Ny session.");
      }
    });
  }

  public void dispose() {
    disposed = true;
    store.removeRepositoryStateListener(repositoryListener);
  }

  private void sendMessage() {
    if (!busy.compareAndSet(false, true)) {
      return;
    }
    String message = input.getText().trim();
    if (message.isEmpty()) {
      busy.set(false);
      return;
    }
    long generation = contextGeneration.get();
    RepositoryContext context = currentRepository();
    if (context == null || generation != contextGeneration.get()) {
      refreshContextLabel();
      appendSystem("Fel: inget aktivt repo med giltigt UUID i 2c8. Meddelandet skickades inte.");
      busy.set(false);
      return;
    }
    refreshContextLabel();
    if (!context.id().equals(sessionRepositoryId)) {
      sessionId = null;
      sessionRepositoryId = context.id();
    }

    input.setText("");
    appendUser(message);
    setBusyUi(true);

    final String sid = sessionId;
    CompletableFuture.supplyAsync(
            () -> {
              try {
                return client.chat(message, sid, context.id(), context.name());
              } catch (Exception ex) {
                return new AgentClient.ChatResult(
                    0, sid == null ? "" : sid, "", java.util.List.of(), ex.getMessage());
              }
            })
        .whenComplete(
            (result, err) ->
                SwingUtilities.invokeLater(
                    () -> {
                      if (disposed) {
                        return;
                      }
                      setBusyUi(false);
                      busy.set(false);
                      RepositoryContext current = currentRepository();
                      if (generation != contextGeneration.get() || current == null || !context.id().equals(current.id())) {
                        sessionId = null;
                        sessionRepositoryId = null;
                        refreshContextLabel();
                        appendSystem("Repo eller workspace ändrades under förfrågan. Svaret visas inte; skicka frågan igen.");
                        return;
                      }
                      if (err != null) {
                        appendSystem("Fel: " + err.getMessage());
                        status.setText("agent: fel");
                        return;
                      }
                      if (result.sessionId() != null && !result.sessionId().isBlank()) {
                        sessionId = result.sessionId();
                      }
                      if (result.httpStatus() == 0) {
                        appendSystem("Fel: " + result.error());
                        status.setText("agent: fel");
                        return;
                      }
                      if (result.error() != null && !result.error().isBlank()) {
                        appendSystem(
                            "HTTP "
                                + result.httpStatus()
                                + " error: "
                                + result.error()
                                + (result.toolsUsed().isEmpty()
                                    ? ""
                                    : " (tools: " + result.toolsUsed() + ")"));
                        status.setText("agent: HTTP " + result.httpStatus());
                        return;
                      }
                      if (result.httpStatus() < 200 || result.httpStatus() >= 300) {
                        appendSystem("HTTP " + result.httpStatus() + " — " + result.reply());
                        status.setText("agent: HTTP " + result.httpStatus());
                        return;
                      }
                      appendAssistant(result.reply());
                      if (!result.toolsUsed().isEmpty()) {
                        appendSystem("tools: " + String.join(", ", result.toolsUsed()));
                      }
                      status.setText("agent: OK");
                    }));
  }

  private void setBusyUi(boolean on) {
    send.setEnabled(!on);
    input.setEnabled(!on);
    status.setText(on ? "agent: väntar…" : status.getText());
  }

  private void appendUser(String text) {
    history.append("Du: " + text + "\n\n");
    history.setCaretPosition(history.getDocument().getLength());
  }

  private void appendAssistant(String text) {
    history.append("JAIne:\n" + text + "\n\n");
    history.setCaretPosition(history.getDocument().getLength());
  }

  private void appendSystem(String text) {
    history.append("[" + text + "]\n\n");
    history.setCaretPosition(history.getDocument().getLength());
  }
}
