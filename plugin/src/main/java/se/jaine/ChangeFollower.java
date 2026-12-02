package se.jaine;

import java.time.Duration;
import java.util.List;
import java.util.function.Consumer;

/**
 * Follows the changes made in 2c8 through the agent, from any chat, and reports them. Runs a thread
 * of its own that waits at the agent for news, and starts again if the agent goes away.
 */
final class ChangeFollower {
  private static final int WAIT_SECONDS = 25;

  private final AgentClient client;
  private final Consumer<List<AgentClient.Change>> listener;
  private final Duration retryAfter;
  private Thread thread;

  ChangeFollower(AgentClient client, Consumer<List<AgentClient.Change>> listener) {
    this(client, listener, Duration.ofSeconds(3));
  }

  ChangeFollower(AgentClient client, Consumer<List<AgentClient.Change>> listener, Duration retryAfter) {
    this.client = client;
    this.listener = listener;
    this.retryAfter = retryAfter;
  }

  /** Starts following from now: what was changed before is not reported. */
  synchronized void start() {
    if (thread != null) return;
    Thread started = new Thread(this::run, "jaine-follow-changes");
    started.setDaemon(true);
    thread = started;
    started.start();
  }

  synchronized void stop() {
    if (thread == null) return;
    thread.interrupt();
    thread = null;
  }

  private synchronized boolean running() {
    return thread == Thread.currentThread();
  }

  private void run() {
    AgentClient.AgentTarget target = null;
    Long since = null;
    while (running()) {
      try {
        AgentClient.AgentTarget current = AgentClient.AgentTarget.current();
        // Another agent has other numbers, so the start is made again.
        if (!current.equals(target)) {
          target = current;
          since = null;
        }
        AgentClient.ChangeBatch batch = client.changes(target, since, WAIT_SECONDS);
        if (since == null || batch.latest() < since) {
          // The first answer, or an agent that has restarted: what comes later is what counts.
          since = batch.latest();
          continue;
        }
        since = batch.latest();
        if (!batch.changes().isEmpty() && running()) listener.accept(batch.changes());
      } catch (InterruptedException ex) {
        return;
      } catch (Exception ex) {
        try {
          Thread.sleep(retryAfter.toMillis());
        } catch (InterruptedException interrupted) {
          return;
        }
      }
    }
  }
}
