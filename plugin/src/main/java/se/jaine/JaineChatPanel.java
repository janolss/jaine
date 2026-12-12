package se.jaine;

import java.awt.BorderLayout;
import java.awt.FlowLayout;
import java.awt.Font;
import java.io.IOException;
import java.net.URI;
import java.nio.file.Path;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;
import javax.swing.BorderFactory;
import javax.swing.JButton;
import javax.swing.JDialog;
import javax.swing.JLabel;
import javax.swing.JOptionPane;
import javax.swing.JPanel;
import javax.swing.JPasswordField;
import javax.swing.JScrollPane;
import java.util.Map;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import javax.swing.Timer;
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
  private MentionPopup mentionPopup;
  /** Changes made in Modeling Tool, by the user or through the agent, make the symbol names stale. */
  private final se.conciliate.extensions.store.event.MTModelStoreListener mentionModelListener =
      new se.conciliate.extensions.store.event.MTModelStoreAdapter() {
        @Override public void modelChanged(se.conciliate.extensions.store.MTModelHeader model,
            se.conciliate.extensions.store.event.ModelChangeEvent event) { invalidateMentions(); }
        @Override public void revisionChanged(se.conciliate.extensions.store.MTModel model,
            se.conciliate.extensions.store.MTWorkspace workspace,
            se.conciliate.extensions.store.MTRepository repository) { invalidateMentions(); }
      };
  private final se.conciliate.extensions.store.event.MTSymbolStoreListener mentionSymbolListener =
      new se.conciliate.extensions.store.MTSymbolStoreAdapter() {
        @Override public void symbolAdded(se.conciliate.extensions.store.MTSymbol symbol,
            se.conciliate.extensions.store.MTWorkspace workspace,
            se.conciliate.extensions.store.MTRepository repository) { invalidateMentions(); }
        @Override public void symbolRemoved(se.conciliate.extensions.store.MTSymbol symbol,
            se.conciliate.extensions.store.MTWorkspace workspace,
            se.conciliate.extensions.store.MTRepository repository) { invalidateMentions(); }
        @Override public void symbolChanged(se.conciliate.extensions.store.MTSymbol symbol,
            se.conciliate.extensions.store.event.SymbolChangeEvent event) { invalidateMentions(); }
        @Override public void revisionChanged(se.conciliate.extensions.store.MTSymbol symbol,
            se.conciliate.extensions.store.MTWorkspace workspace,
            se.conciliate.extensions.store.MTRepository repository) { invalidateMentions(); }
      };
  private volatile se.conciliate.extensions.drawable.DrawableIconFactory iconFactory;
  private volatile String mentionModelId;
  private volatile java.util.List<MentionPopup.Mention> mentionSymbols;
  private volatile long mentionRead;
  private final AtomicBoolean mentionLoading = new AtomicBoolean(false);
  private volatile String mentionNote;
  private static final java.util.logging.Logger LOG = java.util.logging.Logger.getLogger("se.jaine");
  private int statusStart = -1;
  private String statusLine = "";
  private javax.swing.Timer progressTimer;
  private volatile String progressText = "";
  private int progressFrame;
  private final AtomicBoolean progressPolling = new AtomicBoolean(false);
  private final JLabel contextLabel = new JLabel();
  private final JLabel modelLabel = new JLabel("Modell: ingen session");
  private final JLabel projectLabel = new JLabel("Projekt: ingen session");
  private final JLabel sourceLabel = new JLabel("Källa för nästa omgång: ingen");
  private final javax.swing.JComboBox<AgentClient.AvailableProvider> providerBox = new javax.swing.JComboBox<>();
  private final javax.swing.JComboBox<AgentClient.AvailableModel> modelBox = new javax.swing.JComboBox<>();
  /** True while the boxes are filled by the code, so that it does not count as a choice. */
  private boolean updatingBoxes;
  private final javax.swing.JCheckBox allowChanges = new javax.swing.JCheckBox("Tillåt ändringar");
  private volatile boolean allowChangesOn;
  private final javax.swing.JCheckBox followChanges = new javax.swing.JCheckBox("Följ ändringar", true);
  private final ChangeFollower follower = new ChangeFollower(client, changes ->
      SwingUtilities.invokeLater(() -> changesFollowed(changes)));
  /** The models changed since the last look, the latest last. */
  private final java.util.LinkedHashSet<String> followedModels = new java.util.LinkedHashSet<>();
  private boolean followedUnknown;
  private final javax.swing.Timer followTimer = new javax.swing.Timer(500, e -> showFollowedChanges());
  private final JPanel approvalCard = new JPanel(new BorderLayout(8, 4));
  private final JTextArea approvalText = new JTextArea(6, 40);
  private final JButton approveButton = new JButton("Godkänn");
  private final JButton approveSessionButton = new JButton("Godkänn alla i sessionen");
  private final JButton denyButton = new JButton("Neka");
  private volatile CompletableFuture<AgentClient.Decision> pendingApproval;
  private final AtomicLong selectionVersion = new AtomicLong();
  private final JTextArea history = new JTextArea();
  private final JTextField input = new JTextField();
  private final JButton send = new JButton("Skicka");
  private final JButton newSession = new JButton("Töm chatten");
  private final JButton newProviderSession = new JButton("Välj provider och modell");
  private final JButton configureAgent = new JButton("Anslut agent");
  private final JButton chooseModel = new JButton("Välj modell");
  private final JButton chooseProject = new JButton("Välj projekt");
  private final JButton browseArtifacts = new JButton("Artefakter");
  private final JButton browseSources = new JButton("Källor");
  private final JButton selectChatSource = new JButton("Välj källa för nästa omgång");
  private final JButton importSource = new JButton("Importera källa");
  private final JButton abandonSourceImport = new JButton("Överge import");
  private final JButton browseHistory = new JButton("Sessionshistorik");
  private final JButton browseSavedChats = new JButton("Sparade chattar");
  private final JButton openWebView = new JButton("Inställningar (webb)");
  private final JButton createProject = new JButton("Skapa projekt");
  private final JButton abandonProject = new JButton("Överge försök");
  private final AtomicBoolean busy = new AtomicBoolean(false);
  private final MTStore store;
  private final ModelChooser modelChooser;
  private final ProjectChooser projectChooser;
  private final ProjectCreationDialog projectCreationDialog;
  private final ArtifactDialog artifactDialog;
  private final SourceDialog sourceDialog;
  private final SourceImportDialog sourceImportDialog;
  private final java.util.function.Predicate<JPanel> abandonConfirmation;
  private final MTRepositoryStateListener repositoryListener;
  private volatile boolean repositoryClosing;
  private final AtomicLong contextGeneration = new AtomicLong();
  private final AtomicLong modelGeneration = new AtomicLong();
  private final AtomicLong projectGeneration = new AtomicLong();
  private long displayedContextGeneration;
  private volatile boolean disposed;
  private String sessionRepositoryId;
  private String sessionId;
  private String sessionProvider;
  /** The model the running chat uses; changing it keeps the chat, changing provider starts a new one. */
  private String sessionModelId;
  private AgentClient.ProjectCreation pendingCreation;
  private boolean pendingUncertain;
  private PendingSourceImport pendingSourceImport;
  private boolean pendingSourceImportUnknown;
  private SelectedChatSource selectedChatSource;
  interface HistoryDialog {
    default Object choosePage(JPanel panel, String message, Object[] options) { return ManualSession.INSTANCE; }
    String choose(JPanel panel, String current);
    void show(JPanel panel, String text);
    default boolean showPage(JPanel panel, String text, boolean hasNext) { show(panel, text); return false; }
    void close();
  }
  HistoryDialog historyDialog = new HistoryDialog() {
    private JDialog dialog;
    private JTextArea area;
    private JOptionPane pane;
    public Object choosePage(JPanel panel, String message, Object[] options) {
      pane = new JOptionPane(message, JOptionPane.PLAIN_MESSAGE, JOptionPane.OK_CANCEL_OPTION);
      pane.setWantsInput(true);
      pane.setSelectionValues(options);
      pane.setInitialSelectionValue(options[0]);
      return input(panel);
    }
    public String choose(JPanel panel, String current) {
      pane = new JOptionPane(
          "Ange sessions-ID. Historiken visas endast för aktuellt repo och återöppnar inte sessionen.\n"
              + "Äldre obundna sessioner kan inte verifieras.", JOptionPane.PLAIN_MESSAGE,
          JOptionPane.OK_CANCEL_OPTION);
      pane.setWantsInput(true);
      pane.setInitialSelectionValue(current);
      Object value = input(panel);
      return value instanceof String ? (String) value : null;
    }
    private Object input(JPanel panel) {
      JOptionPane currentPane = pane;
      dialog = pane.createDialog(panel, "Sessionshistorik");
      try {
        dialog.setVisible(true);
        Object value = currentPane.getInputValue();
        return value == JOptionPane.UNINITIALIZED_VALUE ? null : value;
      } finally {
        close();
      }
    }
    public void show(JPanel panel, String text) {
      area = new JTextArea(text, 20, 60);
      area.setEditable(false);
      area.setCaretPosition(0);
      pane = new JOptionPane(new JScrollPane(area), JOptionPane.PLAIN_MESSAGE);
      dialog = pane.createDialog(panel, "Sessionshistorik (endast läsning)");
      try {
        dialog.setVisible(true);
      } finally {
        close();
      }
    }
    public boolean showPage(JPanel panel, String text, boolean hasNext) {
      if (!hasNext) { show(panel, text); return false; }
      area = new JTextArea(text, 20, 60);
      area.setEditable(false);
      area.setCaretPosition(0);
      Object next = "Nästa historiksida", close = "Stäng";
      pane = new JOptionPane(new JScrollPane(area), JOptionPane.PLAIN_MESSAGE,
          JOptionPane.DEFAULT_OPTION, null, new Object[] {next, close}, close);
      JOptionPane currentPane = pane;
      dialog = pane.createDialog(panel, "Sessionshistorik (endast läsning)");
      try {
        dialog.setVisible(true);
        return next.equals(currentPane.getValue());
      } finally {
        close();
      }
    }
    public void close() {
      if (area != null) { area.setText(""); area = null; }
      if (pane != null) {
        pane.setInputValue(JOptionPane.UNINITIALIZED_VALUE);
        pane.setSelectionValues(null);
        pane.setMessage(null);
        pane = null;
      }
      if (dialog != null) { dialog.dispose(); dialog = null; }
    }
  };
  private boolean historyDialogOpen;
  enum ManualSession {
    INSTANCE;
    @Override public String toString() { return "Ange sessions-ID manuellt…"; }
  }
  private enum NextSessionPage {
    INSTANCE;
    @Override public String toString() { return "Nästa sida…"; }
  }

  public JaineChatPanel(MTStore store) {
    this(store, (panel, models, initial) -> JOptionPane.showInputDialog(panel,
        "Välj provider eller modell. Frågor och verktygsresultat skickas till modellen och kan lämna datorn, exempelvis med GitHub Copilot.",
        "Providerval",
        JOptionPane.PLAIN_MESSAGE, null, models, initial));
  }

  @FunctionalInterface
  interface ModelChooser {
    Object choose(JPanel panel, Object[] models, Object initial);
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser) {
    this(store, modelChooser, (panel, message, projects, initial) -> JOptionPane.showInputDialog(panel,
        message, "JAIne-projekt",
        JOptionPane.PLAIN_MESSAGE, null, projects, initial));
  }

  @FunctionalInterface
  interface ProjectChooser {
    Object choose(JPanel panel, String message, Object[] projects, Object initial);
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser) {
    this(store, modelChooser, projectChooser, (panel, retry) -> {
      if (retry) return JOptionPane.showConfirmDialog(panel,
          "Föregående utfall är okänt. Försök igen med samma namn och nyckel?\n"
              + "Samma adress och token bevisar inte samma lagring efter omstart eller byte.\n"
              + "Återuppta endast om agenten använder samma projektlagring.",
          "Återuppta projektskapande", JOptionPane.OK_CANCEL_OPTION) == JOptionPane.OK_OPTION ? "" : null;
      return JOptionPane.showInputDialog(panel,
          "Skapa ett lokalt JAIne-projekt (endast namn). Ingen session eller 2c8-koppling skapas.\n"
              + "Agenten måste stödja idempotent projektskapande. Ange namn:",
          "Skapa JAIne-projekt", JOptionPane.PLAIN_MESSAGE);
    });
  }

  @FunctionalInterface
  interface ProjectCreationDialog {
    String choose(JPanel panel, boolean retry);
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser,
      ProjectCreationDialog projectCreationDialog) {
    this(store, modelChooser, projectChooser, projectCreationDialog, panel ->
        JOptionPane.showConfirmDialog(panel,
            "Försöket kan redan ha skapat ett projekt. Om du överger det förloras nyckeln;\n"
                + "ett nytt försök kan skapa en dubblett. Vill du ändå överge försöket?",
            "Överge projektskapande", JOptionPane.YES_NO_OPTION, JOptionPane.WARNING_MESSAGE)
            == JOptionPane.YES_OPTION);
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser,
      ProjectCreationDialog projectCreationDialog, java.util.function.Predicate<JPanel> abandonConfirmation) {
    this(store, modelChooser, projectChooser, projectCreationDialog, abandonConfirmation, new ArtifactDialog() {
      private JDialog dialog;
      private JOptionPane pane;
      private JTextArea text;
      public Object choose(JPanel panel, String message, Object[] options) {
        pane = new JOptionPane(message, JOptionPane.PLAIN_MESSAGE, JOptionPane.OK_CANCEL_OPTION);
        pane.setWantsInput(true);
        pane.setSelectionValues(options);
        pane.setInitialSelectionValue(options[0]);
        JOptionPane currentPane = pane;
        dialog = pane.createDialog(panel, "Projektartefakter");
        try {
          dialog.setVisible(true);
          Object selected = currentPane.getInputValue();
          return selected == JOptionPane.UNINITIALIZED_VALUE ? null : selected;
        } finally {
          close();
        }
      }
      public void show(JPanel panel, AgentClient.Artifact artifact) {
        text = new JTextArea(artifact.text(), 20, 60);
        text.setEditable(false);
        text.setCaretPosition(0);
        pane = new JOptionPane(new JScrollPane(text), JOptionPane.PLAIN_MESSAGE);
        dialog = pane.createDialog(panel, artifact.name() + " — " + artifact.revision());
        try {
          dialog.setVisible(true);
        } finally {
          close();
        }
      }
      public void close() {
        if (text != null) { text.setText(""); text = null; }
        if (pane != null) {
          pane.setInputValue(JOptionPane.UNINITIALIZED_VALUE);
          pane.setSelectionValues(null);
          pane.setMessage(null);
          pane = null;
        }
        if (dialog != null) { dialog.dispose(); dialog = null; }
      }
    });
  }

  interface ArtifactDialog {
    Object choose(JPanel panel, String message, Object[] options);
    void show(JPanel panel, AgentClient.Artifact artifact);
    void close();
  }

  private boolean artifactDialogOpen;
  private boolean sourceDialogOpen;
  private boolean sourceImportDialogOpen;

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser,
      ProjectCreationDialog projectCreationDialog, java.util.function.Predicate<JPanel> abandonConfirmation,
      ArtifactDialog artifactDialog) {
    this(store, modelChooser, projectChooser, projectCreationDialog, abandonConfirmation,
        artifactDialog, defaultSourceDialog());
  }

  interface SourceDialog {
    Object choose(JPanel panel, String message, Object[] options);
    void show(JPanel panel, AgentClient.Source source);
    void close();
  }

  private static SourceDialog defaultSourceDialog() {
    return new SourceDialog() {
      private JDialog dialog;
      private JOptionPane pane;
      private JTextArea text;
      public Object choose(JPanel panel, String message, Object[] options) {
        pane = new JOptionPane(message, JOptionPane.PLAIN_MESSAGE, JOptionPane.OK_CANCEL_OPTION);
        pane.setWantsInput(true);
        pane.setSelectionValues(options);
        pane.setInitialSelectionValue(options[0]);
        JOptionPane currentPane = pane;
        dialog = pane.createDialog(panel, "Projektkällor");
        try {
          dialog.setVisible(true);
          Object selected = currentPane.getInputValue();
          return selected == JOptionPane.UNINITIALIZED_VALUE ? null : selected;
        } finally {
          close();
        }
      }
      public void show(JPanel panel, AgentClient.Source source) {
        text = new JTextArea(source.text(), 20, 60);
        text.setEditable(false);
        text.setCaretPosition(0);
        pane = new JOptionPane(new JScrollPane(text), JOptionPane.PLAIN_MESSAGE);
        dialog = pane.createDialog(panel, "Projektkälla " + source.sourceId() + " (endast läsning)");
        try {
          dialog.setVisible(true);
        } finally {
          close();
        }
      }
      public void close() {
        if (text != null) { text.setText(""); text = null; }
        if (pane != null) {
          pane.setInputValue(JOptionPane.UNINITIALIZED_VALUE);
          pane.setSelectionValues(null);
          pane.setMessage(null);
          pane = null;
        }
        if (dialog != null) { dialog.dispose(); dialog = null; }
      }
    };
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser,
      ProjectCreationDialog projectCreationDialog, java.util.function.Predicate<JPanel> abandonConfirmation,
      ArtifactDialog artifactDialog, SourceDialog sourceDialog) {
    this(store, modelChooser, projectChooser, projectCreationDialog, abandonConfirmation,
        artifactDialog, sourceDialog, defaultSourceImportDialog());
  }

  interface SourceImportDialog {
    Path chooseFile(JPanel panel, String projectId);
    boolean confirmImport(JPanel panel, String fileName, int byteLength, String projectId);
    boolean confirmRetry(JPanel panel, String sourceId, int byteLength, boolean outcomeUnknown);
    boolean confirmAbandon(JPanel panel, String sourceId);
    void close();
  }

  private static SourceImportDialog defaultSourceImportDialog() {
    return new SourceImportDialog() {
      private JDialog dialog;
      private JOptionPane pane;
      private javax.swing.JFileChooser chooser;

      public Path chooseFile(JPanel panel, String projectId) {
        class ManagedChooser extends javax.swing.JFileChooser {
          JDialog createDialogFor(JPanel parent) { return super.createDialog(parent); }
        }
        ManagedChooser managed = new ManagedChooser();
        javax.swing.JFileChooser currentChooser = managed;
        chooser = currentChooser;
        currentChooser.setMultiSelectionEnabled(false);
        currentChooser.setFileSelectionMode(javax.swing.JFileChooser.FILES_ONLY);
        currentChooser.setDialogTitle("Välj lokal UTF-8-källfil");
        boolean[] approved = {false};
        JDialog currentDialog = managed.createDialogFor(panel);
        dialog = currentDialog;
        bindSourceChooserActions(currentChooser, value -> approved[0] = value,
            () -> { if (dialog == currentDialog) currentDialog.setVisible(false); });
        currentDialog.setTitle("Importera källfil till projekt " + projectId);
        try {
          currentDialog.setVisible(true);
          if (dialog != currentDialog || chooser != currentChooser || !approved[0]
              || currentChooser.getSelectedFile() == null) return null;
          return currentChooser.getSelectedFile().toPath();
        } finally {
          close();
        }
      }

      public boolean confirmImport(JPanel panel, String fileName, int byteLength, String projectId) {
        return confirm(panel, "Importera innehållet i " + fileName + " (" + byteLength + " UTF-8-byte) "
            + "som en ny, beständig källa till projekt " + projectId + "?\n"
            + "Endast textinnehållet skickas. Ingen 2c8- eller modellskrivning görs.\n"
            + "Utfallet sparas bara i panelens minne; stäng inte panelen vid okänt utfall.",
            "Bekräfta källimport");
      }

      public boolean confirmRetry(JPanel panel, String sourceId, int byteLength, boolean outcomeUnknown) {
        return confirm(panel, (outcomeUnknown ? "Föregående PUT kan redan ha sparat källan. " : "")
            + "Återuppta med samma source-UUID och exakt samma innehåll (" + byteLength
            + " UTF-8-byte)? Det kan säkert dedupliceras endast om agenten använder samma lagring.\n"
            + "Samma adress och token bevisar inte samma agent eller lagring. Fortsätt bara om du vet "
            + "att lagringen är densamma. UUID: " + sourceId,
            "Återuppta källimport");
      }

      public boolean confirmAbandon(JPanel panel, String sourceId) {
        return confirm(panel, "Överge det lokala importförsöket " + sourceId + "?\n"
            + "Källan kan redan vara sparad. Övergivning raderar inget; en ny import kan skapa en dubblett.",
            "Överge källimport");
      }

      private boolean confirm(JPanel panel, String message, String title) {
        pane = new JOptionPane(message, JOptionPane.WARNING_MESSAGE, JOptionPane.YES_NO_OPTION);
        JOptionPane currentPane = pane;
        dialog = pane.createDialog(panel, title);
        try {
          dialog.setVisible(true);
          return Integer.valueOf(JOptionPane.YES_OPTION).equals(currentPane.getValue());
        } finally {
          close();
        }
      }

      public void close() {
        if (chooser != null) {
          chooser.setSelectedFile(null);
          chooser = null;
        }
        if (pane != null) {
          pane.setInputValue(JOptionPane.UNINITIALIZED_VALUE);
          pane.setMessage(null);
          pane = null;
        }
        if (dialog != null) { dialog.dispose(); dialog = null; }
      }
    };
  }

  static void bindSourceChooserActions(javax.swing.JFileChooser chooser, Consumer<Boolean> decision,
      Runnable dismissDialog) {
    chooser.addActionListener(event -> {
      decision.accept(javax.swing.JFileChooser.APPROVE_SELECTION.equals(event.getActionCommand()));
      dismissDialog.run();
    });
  }

  JaineChatPanel(MTStore store, ModelChooser modelChooser, ProjectChooser projectChooser,
      ProjectCreationDialog projectCreationDialog, java.util.function.Predicate<JPanel> abandonConfirmation,
      ArtifactDialog artifactDialog, SourceDialog sourceDialog, SourceImportDialog sourceImportDialog) {
    super(new BorderLayout(8, 8));
    this.store = java.util.Objects.requireNonNull(store, "MTStore saknas");
    this.modelChooser = java.util.Objects.requireNonNull(modelChooser);
    this.projectChooser = java.util.Objects.requireNonNull(projectChooser);
    this.projectCreationDialog = java.util.Objects.requireNonNull(projectCreationDialog);
    this.abandonConfirmation = java.util.Objects.requireNonNull(abandonConfirmation);
    this.artifactDialog = java.util.Objects.requireNonNull(artifactDialog);
    this.sourceDialog = java.util.Objects.requireNonNull(sourceDialog);
    this.sourceImportDialog = java.util.Objects.requireNonNull(sourceImportDialog);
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
    top.add(status, BorderLayout.WEST);
    contextLabel.setBorder(BorderFactory.createEmptyBorder(4, 0, 4, 0));
    store.addRepositoryStateListener(repositoryListener);
    try {
      store.getModelStore().addMTModelStoreListener(mentionModelListener);
      store.getSymbolStore().addMTSymbolStoreListener(mentionSymbolListener);
    } catch (RuntimeException ignored) {
      // Without the events the names are read again after a minute, and after each answer.
    }
    refreshContextLabel();

    JPanel header = new JPanel(new BorderLayout());
    header.add(top, BorderLayout.NORTH);
    header.add(activeModelLabel, BorderLayout.CENTER);

    history.setEditable(false);
    history.setLineWrap(true);
    history.setWrapStyleWord(true);
    history.setFont(new Font(Font.MONOSPACED, Font.PLAIN, 13));

    JPanel bottom = new JPanel(new BorderLayout(8, 4));
    JPanel composer = new JPanel(new BorderLayout(8, 0));
    composer.add(input, BorderLayout.CENTER);
    JPanel composerButtons = new JPanel(new java.awt.GridLayout(2, 1, 0, 4));
    composerButtons.add(send);
    composerButtons.add(newSession);
    newSession.setToolTipText("Rensar chatten och börjar en ny session med samma modell. Modellen minns inget av det tidigare.");
    composer.add(composerButtons, BorderLayout.EAST);
    JPanel choices = new JPanel(new java.awt.GridLayout(2, 2, 8, 4));
    choices.add(providerBox);
    choices.add(modelBox);
    choices.add(allowChanges);
    choices.add(followChanges);
    followChanges.setToolTipText("Öppnar nya modeller och läser om modellen i 2c8 när den ändras via agenten, "
        + "även när ändringen görs från JAIne-webben.");
    followTimer.setRepeats(false);
    allowChanges.setToolTipText("Godkänner alla ändringar i den här chatten utan att fråga.");
    approvalText.setEditable(false);
    approvalText.setLineWrap(true);
    approvalText.setWrapStyleWord(true);
    approvalText.setFont(new Font(Font.MONOSPACED, Font.PLAIN, 13));
    JPanel approvalButtons = new JPanel(new FlowLayout(FlowLayout.LEFT, 4, 0));
    approvalButtons.add(approveButton);
    approvalButtons.add(approveSessionButton);
    approvalButtons.add(denyButton);
    approvalCard.setBorder(BorderFactory.createTitledBorder("Bekräfta ändring i 2c8"));
    approvalCard.add(new JScrollPane(approvalText), BorderLayout.CENTER);
    approvalCard.add(approvalButtons, BorderLayout.SOUTH);
    approvalCard.setVisible(false);
    JPanel above = new JPanel(new BorderLayout(0, 4));
    above.add(approvalCard, BorderLayout.NORTH);
    above.add(choices, BorderLayout.CENTER);
    activeModelLabel.setForeground(java.awt.Color.GRAY);
    bottom.add(above, BorderLayout.NORTH);
    bottom.add(composer, BorderLayout.CENTER);
    for (javax.swing.JComponent component : new javax.swing.JComponent[] {status, input, send, providerBox, modelBox,
        allowChanges, followChanges, approveButton, approveSessionButton, denyButton, newSession}) {
      component.setFont(component.getFont().deriveFont(component.getFont().getSize2D() + 1f));
    }
    // A clear frame so that it is easy to see where to type; it turns blue while the field has focus.
    input.setBorder(inputBorder(false));
    mentionPopup = new MentionPopup(input, this::activeMentions, () -> mentionNote);
    input.addFocusListener(new java.awt.event.FocusAdapter() {
      @Override public void focusGained(java.awt.event.FocusEvent e) { input.setBorder(inputBorder(true)); }
      @Override public void focusLost(java.awt.event.FocusEvent e) { input.setBorder(inputBorder(false)); }
    });
    providerBox.setToolTipText("Provider");
    modelBox.setToolTipText("Modell");
    providerBox.setRenderer(placeholderRenderer("Välj provider"));
    modelBox.setRenderer(placeholderRenderer("Välj modell"));

    add(header, BorderLayout.NORTH);
    add(new JScrollPane(history), BorderLayout.CENTER);
    add(bottom, BorderLayout.SOUTH);

    providerBox.addActionListener(e -> {
      if (!updatingBoxes && providerBox.getSelectedItem() instanceof AgentClient.AvailableProvider provider)
        selectProvider(provider);
    });
    modelBox.addActionListener(e -> {
      if (!updatingBoxes && modelBox.getSelectedItem() instanceof AgentClient.AvailableModel model
          && providerBox.getSelectedItem() instanceof AgentClient.AvailableProvider provider)
        changeModel(provider, model);
    });
    approveButton.addActionListener(e -> answerApproval(AgentClient.Decision.APPROVE));
    approveSessionButton.addActionListener(e -> answerApproval(AgentClient.Decision.APPROVE_SESSION));
    denyButton.addActionListener(e -> answerApproval(AgentClient.Decision.DENY));
    allowChanges.addActionListener(e -> {
      allowChangesOn = allowChanges.isSelected();
      String sid = sessionId;
      // Switched off, the agent asks again.
      if (!allowChangesOn && sid != null) revokeApproval(sid);
    });
    followChanges.addActionListener(e -> {
      if (followChanges.isSelected()) follower.start();
      else {
        follower.stop();
        followTimer.stop();
        followedModels.clear();
        followedUnknown = false;
      }
    });
    // On from the start, so the box and the follower agree.
    if (followChanges.isSelected()) follower.start();
    send.addActionListener(e -> sendMessage());
    input.addActionListener(e -> sendMessage());
    chooseModel.addActionListener(e -> chooseModel());
    newProviderSession.addActionListener(e -> startProviderSession());
    configureAgent.addActionListener(e -> configureAgent());
    chooseProject.addActionListener(e -> chooseProject());
    browseArtifacts.addActionListener(e -> browseArtifacts());
    browseSources.addActionListener(e -> browseSources());
    selectChatSource.addActionListener(e -> {
      if (selectedChatSource != null) clearChatSource();
      else browseChatSources();
    });
    importSource.addActionListener(e -> importSource());
    abandonSourceImport.addActionListener(e -> abandonSourceImport());
    browseHistory.addActionListener(e -> browseHistory());
    browseSavedChats.addActionListener(e -> browseSavedChats());
    openWebView.addActionListener(e -> openWebView());
    createProject.addActionListener(e -> createProject());
    abandonProject.addActionListener(e -> abandonProject());
    newSession.addActionListener(
        e -> {
          applyPendingContextChange();
          endSessionApproval(sessionId);
          sessionId = null;
          sessionProvider = null;
          sessionModelId = null;
          modelGeneration.incrementAndGet();
          projectGeneration.incrementAndGet();
          clearChatSource();
          modelLabel.setText("Modell: ingen session");
          projectLabel.setText("Projekt: ingen session");
          history.setText("");
          appendSystem("Chatten är tömd. Nästa meddelande startar en ny session.");
        });

    refreshAgentStatus();
    // The providers are fetched when the panel is shown, not when it is built.
    addHierarchyListener(e -> {
      if ((e.getChangeFlags() & java.awt.event.HierarchyEvent.SHOWING_CHANGED) != 0
          && isShowing() && providerBox.getItemCount() == 0) loadProviders();
    });
  }

  /** How the model was shown: the zoom and the scroll position. */
  private record ViewState(int scale, java.awt.Point scroll) {}

  private static java.awt.Component findModelingView(java.awt.Component component, int depth) {
    if (component == null || depth > 12) return null;
    if (component.getClass().getName().equals("se.conciliate.mt.shell.modeling.impl.DefaultModelingView"))
      return component;
    if (component instanceof java.awt.Container container)
      for (java.awt.Component child : container.getComponents()) {
        java.awt.Component found = findModelingView(child, depth + 1);
        if (found != null) return found;
      }
    return null;
  }

  /** Reads the zoom and scroll position from Modeling Tool's own view. This is not an API, so it may fail. */
  private static ViewState readViewState(java.awt.Component root) {
    java.awt.Component view = findModelingView(root, 0);
    if (view == null) return null;
    try {
      Object scale = view.getClass().getMethod("getScale").invoke(view);
      Object scroll = view.getClass().getMethod("getScrollValue").invoke(view);
      if (scale instanceof Integer value && scroll instanceof java.awt.Point point)
        return new ViewState(value, new java.awt.Point(point));
    } catch (ReflectiveOperationException | RuntimeException | LinkageError ignored) {
      // The view is then shown as Modeling Tool opens it.
    }
    return null;
  }

  private static boolean applyViewState(java.awt.Component root, ViewState state) {
    java.awt.Component view = findModelingView(root, 0);
    if (view == null || view.getWidth() <= 0) return false;
    try {
      view.getClass().getMethod("setScale", int.class, boolean.class).invoke(view, state.scale(), false);
      view.getClass().getMethod("setScrollValue", java.awt.Point.class).invoke(view, state.scroll());
      return true;
    } catch (ReflectiveOperationException | RuntimeException | LinkageError ex) {
      return false;
    }
  }

  /** Waits for the reopened model to be shown and puts the zoom and scroll position back. */
  private void restoreView(se.conciliate.extensions.ui.Binder activeBinder, String title, ViewState state,
      boolean quiet) {
    int[] tries = {0};
    javax.swing.Timer timer = new javax.swing.Timer(150, null);
    timer.addActionListener(e -> {
      boolean done = false;
      if (!disposed) {
        var page = activeBinder.getSelectedPage();
        done = page.isPresent() && title.equals(page.get().getTitle())
            && applyViewState(page.get().getComponent(), state);
      }
      if (done || disposed || ++tries[0] >= 25) {
        timer.stop();
        if (!disposed && !(done && quiet)) appendSystem(done ? "Zoomnivån och positionen återställdes."
            : "Kunde inte återställa zoomnivån och positionen.");
      }
    });
    timer.start();
  }

  /** Finds the model tab's own button for refreshing from the database, which Modeling Tool shows with a hint. */
  private static javax.swing.JComponent findRefreshButton(java.awt.Component start) {
    // The button is outside the page's own components, so the whole window is searched. Each open model has one,
    // and only the one of the tab that is shown is visible.
    java.awt.Component root = SwingUtilities.getWindowAncestor(start);
    return findRefreshButton(root == null ? start : root, 0);
  }

  private static javax.swing.JComponent findRefreshButton(java.awt.Component component, int depth) {
    if (component == null || depth > 40) return null;
    if (component instanceof javax.swing.JComponent jc && component.isShowing()) {
      String hint = String.valueOf(jc.getToolTipText()).toLowerCase(java.util.Locale.ROOT);
      if (hint.contains("från databasen") || hint.contains("from the database") || hint.contains("from database"))
        return jc;
    }
    if (component instanceof java.awt.Container container)
      for (java.awt.Component child : container.getComponents()) {
        javax.swing.JComponent found = findRefreshButton(child, depth + 1);
        if (found != null) return found;
      }
    return null;
  }

  /** Presses the button. Modeling Tool's own tool button is no Swing button, so its action or a click is used. */
  private static boolean pressButton(javax.swing.JComponent button) {
    if (button instanceof javax.swing.AbstractButton swingButton) {
      if (!swingButton.isEnabled()) return false;
      swingButton.doClick();
      return true;
    }
    try {
      if (button.getClass().getMethod("getAction").invoke(button) instanceof javax.swing.Action action) {
        if (!action.isEnabled()) return false;
        action.actionPerformed(new java.awt.event.ActionEvent(button, java.awt.event.ActionEvent.ACTION_PERFORMED,
            String.valueOf(action.getValue(javax.swing.Action.ACTION_COMMAND_KEY))));
        return true;
      }
    } catch (ReflectiveOperationException | RuntimeException | LinkageError ignored) {
      // A click is tried instead.
    }
    if (!button.isEnabled()) return false;
    long now = System.currentTimeMillis();
    int x = button.getWidth() / 2;
    int y = button.getHeight() / 2;
    for (int id : new int[] {java.awt.event.MouseEvent.MOUSE_PRESSED, java.awt.event.MouseEvent.MOUSE_RELEASED,
        java.awt.event.MouseEvent.MOUSE_CLICKED})
      button.dispatchEvent(new java.awt.event.MouseEvent(button, id, now, 0, x, y, 1, false,
          java.awt.event.MouseEvent.BUTTON1));
    return true;
  }

  private volatile se.conciliate.extensions.ui.Shell shell;
  private volatile se.conciliate.extensions.ui.Binder binder;

  private final javax.swing.JLabel activeModelLabel = new javax.swing.JLabel(" ");
  private final se.conciliate.extensions.ui.BinderAdapter binderListener =
      new se.conciliate.extensions.ui.BinderAdapter() {
        @Override public void pageOpened(se.conciliate.extensions.ui.BinderEvent event) { updateActiveModelLabel(); }
        @Override public void pageSelected(se.conciliate.extensions.ui.BinderEvent event) { updateActiveModelLabel(); }
        @Override public void pageClosed(se.conciliate.extensions.ui.BinderEvent event) { updateActiveModelLabel(); }
      };

  void setUiServices(se.conciliate.extensions.ui.Shell shell, se.conciliate.extensions.ui.Binder binder) {
    this.shell = shell;
    se.conciliate.extensions.ui.Binder previous = this.binder;
    this.binder = binder;
    if (previous != binder) {
      if (previous != null) previous.removeBinderListener(binderListener);
      if (binder != null) binder.addBinderListener(binderListener);
    }
    SwingUtilities.invokeLater(this::updateActiveModelLabel);
  }

  /** The id and title of the model that is open in the active tab, or null. Must run on the Swing thread. */
  private String[] activeModelContext() {
    se.conciliate.extensions.ui.Binder activeBinder = binder;
    if (activeBinder == null) return null;
    try {
      var page = activeBinder.getSelectedPage();
      if (page.isPresent() && page.get().getContent() instanceof se.conciliate.extensions.store.MTModelHeader header)
        return new String[] {header.getUUID(), header.getTitle()};
    } catch (RuntimeException ignored) {
      // Without the active model the question is sent without it.
    }
    return null;
  }

  /** The symbol names are read again at the next "@", e.g. after the model has changed. */
  private void invalidateMentions() {
    // The old list is shown until the new one has been read.
    mentionRead = 0;
  }

  /** The icons of the symbols come from Modeling Tool; set when the service is there. */
  void setIconFactory(se.conciliate.extensions.drawable.DrawableIconFactory factory) {
    this.iconFactory = factory;
    this.mentionSymbols = null;
  }

  /** The symbols of the model in the active tab, for "@". Null while they are being read. */
  private java.util.List<MentionPopup.Mention> activeMentions() {
    se.conciliate.extensions.ui.Binder activeBinder = binder;
    if (activeBinder == null) {
      mentionNote = "Kan inte läsa modellen: Binder saknas.";
      return java.util.List.of();
    }
    se.conciliate.extensions.store.MTModelHeader header;
    try {
      var page = activeBinder.getSelectedPage();
      if (page.isEmpty() || !(page.get().getContent() instanceof se.conciliate.extensions.store.MTModelHeader found)) {
        mentionNote = "Ingen modell är öppen i aktiv flik.";
        return java.util.List.of();
      }
      header = found;
    } catch (RuntimeException ex) {
      mentionNote = "Kan inte läsa aktiv flik: " + ex;
      return java.util.List.of();
    }
    se.conciliate.extensions.store.MTLanguageHeader language = mentionLanguage();
    // The names are in the language of the open model, so a change of language reads them again.
    String id = header.getUUID() + "|" + (language == null ? "" : language.getUUID());
    java.util.List<MentionPopup.Mention> known = id.equals(mentionModelId) ? mentionSymbols : null;
    boolean stale = known == null || System.currentTimeMillis() - mentionRead > 60_000;
    mentionNote = known == null ? "Läser symbolerna i modellen …" : "Inga symboler matchar.";
    if (stale && mentionLoading.compareAndSet(false, true)) {
      se.conciliate.extensions.drawable.DrawableIconFactory factory = iconFactory;
      CompletableFuture.supplyAsync(() -> readMentions(header, factory, language))
          .whenComplete((list, err) -> SwingUtilities.invokeLater(() -> {
            mentionLoading.set(false);
            if (disposed) return;
            mentionModelId = id;
            if (err != null) {
              LOG.log(java.util.logging.Level.WARNING, "JAIne: could not read the symbols of the model", err);
              mentionNote = "Kunde inte läsa symbolerna: " + (err.getCause() != null ? err.getCause() : err);
            } else {
              LOG.info("JAIne: read " + list.size() + " symbols of the model for @");
              if (list.isEmpty()) mentionNote = "Modellen har inga symboler att välja.";
            }
            mentionSymbols = err == null && list != null ? list : java.util.List.of();
            mentionRead = System.currentTimeMillis();
            mentionPopup.refresh();
          }));
    }
    return known;
  }

  /** The language that Modeling Tool shows the model in; the one of the shell, else the store's. */
  private se.conciliate.extensions.store.MTLanguageHeader mentionLanguage() {
    try {
      se.conciliate.extensions.ui.Shell activeShell = shell;
      if (activeShell != null) {
        var language = activeShell.getCurrentLanguage();
        if (language != null) return language;
      }
    } catch (RuntimeException ignored) {
      // Falls back to the store's language.
    }
    try {
      return store.getCurrentLanguage();
    } catch (RuntimeException ex) {
      return null;
    }
  }

  private static java.util.List<MentionPopup.Mention> readMentions(
      se.conciliate.extensions.store.MTModelHeader header,
      se.conciliate.extensions.drawable.DrawableIconFactory factory,
      se.conciliate.extensions.store.MTLanguageHeader language) {
    try {
      java.util.Map<String, MentionPopup.Mention> found = new java.util.LinkedHashMap<>();
      java.util.Map<String, javax.swing.Icon> icons = new java.util.HashMap<>();
      for (var symbol : header.findSymbolHeaders()) {
        String title = language == null ? null : symbol.getTitle(language);
        if (title == null || title.isBlank()) title = symbol.getTitle();
        if (title == null || title.isBlank()) continue;
        String type = symbol.getType() == null ? "" : symbol.getType().getName();
        javax.swing.Icon icon = null;
        var variant = symbol.getVariant();
        if (factory != null && variant != null) {
          icon = icons.computeIfAbsent(variant.getName(), key -> {
            try {
              return factory.createDrawableIcon(variant, new java.awt.Dimension(16, 16));
            } catch (RuntimeException ex) {
              return null;
            }
          });
        }
        found.putIfAbsent(symbol.getUUID(), new MentionPopup.Mention(symbol.getUUID(), title, type, icon));
      }
      return new java.util.ArrayList<>(found.values());
    } catch (Exception ex) {
      throw new IllegalStateException("Kunde inte läsa symbolerna", ex);
    }
  }

  private static final String[] SPINNER = {"⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"};

  /** Shows a spinner and how far the answer has come while the model works; asks the agent once a second. */
  private void startProgress(String sessionIdToWatch) {
    stopProgress();
    progressText = "Förbereder svaret …";
    progressFrame = 0;
    progressTimer = new javax.swing.Timer(120, e -> {
      progressFrame++;
      if (sessionIdToWatch != null && progressFrame % 8 == 0 && progressPolling.compareAndSet(false, true)) {
        CompletableFuture.runAsync(() -> {
          try {
            String text = progressSummary(client.chatProgress(sessionIdToWatch));
            if (!text.isEmpty()) progressText = text;
          } catch (Exception ignored) {
            // The answer itself reports failures.
          } finally {
            progressPolling.set(false);
          }
        });
      }
      showStatus(SPINNER[progressFrame % SPINNER.length] + " " + progressText);
    });
    showStatus(SPINNER[0] + " " + progressText);
    progressTimer.start();
  }

  private void stopProgress() {
    if (progressTimer != null) progressTimer.stop();
    progressTimer = null;
    clearStatus();
    statusLine = "";
  }

  /** The status is written where the answer will appear, at the end of the history, and is replaced in place. */
  private void showStatus(String line) {
    int length = history.getDocument().getLength();
    if (statusStart < 0 || statusStart > length) statusStart = length;
    statusLine = line;
    history.replaceRange("JAIne:\n" + line + "\n\n", statusStart, length);
    history.setCaretPosition(history.getDocument().getLength());
  }

  private void clearStatus() {
    if (statusStart < 0) return;
    int length = history.getDocument().getLength();
    if (statusStart < length) history.replaceRange("", statusStart, length);
    statusStart = -1;
  }

  /** As progressText in the web chat (agent-rs/web/simple.js). */
  private static String progressSummary(Map<?, ?> progress) {
    if (!Boolean.TRUE.equals(progress.get("running"))) return "";
    int count = progress.get("count") instanceof Number n ? n.intValue() : 0;
    java.util.List<String> calls = new java.util.ArrayList<>();
    if (progress.get("steps") instanceof java.util.List<?> steps) {
      for (Object step : steps) {
        if (step instanceof Map<?, ?> m && m.get("tool") instanceof String tool)
          calls.add(Boolean.TRUE.equals(m.get("failed")) ? tool + " (misslyckades)" : tool);
      }
    }
    if (count > calls.size()) calls.add(0, "…");
    Object phase = progress.get("phase");
    if (phase == null && count == 0) return "Förbereder svaret …";
    String model = progress.get("draft") instanceof String d && !d.isEmpty() ? "skriver svaret"
        : Boolean.TRUE.equals(progress.get("thinking")) ? "modellen tänker" : "väntar på modellen";
    String doing = "model".equals(phase) ? model : "tool".equals(phase) ? "kör " + progress.get("tool") : null;
    if (doing != null) doing = Character.toUpperCase(doing.charAt(0)) + doing.substring(1);
    String seconds = progress.get("seconds") instanceof Number n ? " (" + n.intValue() + " s)" : "";
    StringBuilder text = new StringBuilder();
    if (doing != null) text.append(doing).append(seconds).append(".");
    if (!calls.isEmpty()) text.append(text.length() > 0 ? " " : "").append("Anrop: ").append(String.join(", ", calls)).append(".");
    return text.toString();
  }

  private static javax.swing.border.Border inputBorder(boolean focused) {
    java.awt.Color line = focused ? new java.awt.Color(0x639FE2) : new java.awt.Color(0xA7A7A7);
    return BorderFactory.createCompoundBorder(
        BorderFactory.createLineBorder(line, 2, true), BorderFactory.createEmptyBorder(6, 8, 6, 8));
  }

  private void updateActiveModelLabel() {
    if (disposed) return;
    String[] model = activeModelContext();
    activeModelLabel.setText(model == null ? "Ingen modell är öppen. Frågan skickas utan aktiv modell."
        : "Aktiv modell för kontext: " + model[1]);
  }

  /**
   * A trial: after a change has been made, closes and opens the model of the active tab, to see
   * whether Modeling Tool then shows the change. It reports what it found in the chat.
   */
  private void reopenActiveModel() {
    reopenModel(false);
  }

  /** As {@link #reopenActiveModel()}; quiet, it says nothing when the model was read again. */
  private void reopenModel(boolean quiet) {
    invalidateMentions();
    se.conciliate.extensions.ui.Shell activeShell = shell;
    se.conciliate.extensions.ui.Binder activeBinder = binder;
    if (activeShell == null || activeBinder == null) {
      appendSystem("Kunde inte läsa om modellen: " + (activeShell == null ? "Shell" : "Binder")
          + " finns inte som tjänst för pluginet.");
      return;
    }
    try {
      var page = activeBinder.getSelectedPage();
      if (page.isEmpty()) {
        appendSystem("Ingen modell är öppen att läsa om.");
        return;
      }
      Object content = page.get().getContent();
      String title = page.get().getTitle();
      if (!(content instanceof se.conciliate.extensions.store.MTModelHeader header)) {
        appendSystem("Aktiv flik (" + title + ") är ingen modell: "
            + (content == null ? "inget innehåll" : content.getClass().getName()));
        return;
      }
      if (!page.get().isSaved()) {
        appendSystem("Modellen " + title + " har osparade ändringar och öppnas inte om. Öppna den igen själv.");
        return;
      }
      // The tab's own refresh button keeps the zoom and position, so it is used when it is found.
      javax.swing.JComponent refresh = findRefreshButton(page.get().getComponent());
      if (refresh != null && pressButton(refresh)) {
        if (!quiet) appendSystem("Modellen " + title + " uppdaterades från databasen.");
        return;
      }
      ViewState viewState = readViewState(page.get().getComponent());
      // Closing is not finished when the call returns, so the model is opened when the tab reports it is closed.
      java.util.concurrent.atomic.AtomicBoolean closed = new java.util.concurrent.atomic.AtomicBoolean();
      activeBinder.closePage(page.get(), false, () -> SwingUtilities.invokeLater(() -> {
        closed.set(true);
        try {
          activeShell.open(header);
          if (!quiet) appendSystem("Modellen " + title + " stängdes och öppnades igen.");
          if (viewState != null) restoreView(activeBinder, title, viewState, quiet);
        } catch (RuntimeException ex) {
          appendSystem("Modellen " + title + " stängdes men kunde inte öppnas igen: "
              + ex.getClass().getSimpleName() + (ex.getMessage() == null ? "" : " – " + ex.getMessage()));
        }
      }));
      javax.swing.Timer check = new javax.swing.Timer(3000, e -> {
        if (!closed.get() && !disposed)
          appendSystem("Modellen " + title + " stängdes inte (fliken svarade inte på stängningen).");
      });
      check.setRepeats(false);
      check.start();
    } catch (RuntimeException ex) {
      appendSystem("Kunde inte läsa om modellen: " + ex.getClass().getSimpleName()
          + (ex.getMessage() == null ? "" : " – " + ex.getMessage()));
    }
  }

  /** Whether any of the approved calls can change a model. Taking or releasing the write lock cannot. */
  private static boolean changedModels(java.util.List<String> tools) {
    for (String tool : tools) if (!tool.startsWith("lock_") && !tool.startsWith("unlock_")) return true;
    return false;
  }

  /** Changes made through the agent reached the panel. Runs on the Swing thread. */
  private void changesFollowed(java.util.List<AgentClient.Change> changes) {
    if (disposed || !followChanges.isSelected()) return;
    RepositoryContext repo = currentRepository();
    if (repo == null) return;
    for (AgentClient.Change change : changes) {
      if (!repo.id().equalsIgnoreCase(change.repositoryId())) continue;
      // A new model is opened at once, so that it can be seen being filled in.
      if (change.createdModelId() != null) openCreatedModel(change.createdModelId(), 0);
      if (change.modelIds().isEmpty() && change.createdModelId() == null) followedUnknown = true;
      for (String model : change.modelIds()) {
        // The latest change goes last.
        followedModels.remove(model);
        followedModels.add(model);
      }
    }
    // Changes come in a sequence. The model is read again at most twice a second while they come,
    // not only when they have stopped, so that the symbols are seen being placed.
    if ((!followedModels.isEmpty() || followedUnknown) && !followTimer.isRunning()) followTimer.start();
  }

  private void showFollowedChanges() {
    String model = null;
    for (String id : followedModels) model = id;
    boolean unknown = followedUnknown;
    followedModels.clear();
    followedUnknown = false;
    if (disposed || !followChanges.isSelected()) return;
    if (model != null) followModel(model);
    else if (unknown) reopenModel(true);
  }

  /**
   * Opens a model that did not exist before. 2c8 may not have told this client about it yet, so
   * it is looked for a few times before giving up.
   */
  private void openCreatedModel(String modelId, int attempt) {
    se.conciliate.extensions.ui.Shell activeShell = shell;
    if (disposed || activeShell == null || !followChanges.isSelected()) return;
    try {
      var headers = store.getCurrentWorkspace().findModelHeadersByUUID(java.util.List.of(modelId));
      try {
        if (headers.hasNext()) {
          activeShell.open(headers.next());
          return;
        }
      } finally {
        headers.dispose();
      }
    } catch (Exception ex) {
      appendSystem("Kunde inte öppna den nya modellen: " + ex.getClass().getSimpleName()
          + (ex.getMessage() == null ? "" : " – " + ex.getMessage()));
      return;
    }
    if (attempt >= 8) return;
    javax.swing.Timer again = new javax.swing.Timer(1000, e -> openCreatedModel(modelId, attempt + 1));
    again.setRepeats(false);
    again.start();
  }

  /** Shows the model that was changed: opened if it was not open, otherwise read again. */
  private void followModel(String modelId) {
    se.conciliate.extensions.ui.Shell activeShell = shell;
    se.conciliate.extensions.ui.Binder activeBinder = binder;
    if (activeShell == null || activeBinder == null) return;
    try {
      var selected = activeBinder.getSelectedPage();
      for (var page : activeBinder.findAllPages()) {
        if (!(page.getContent() instanceof se.conciliate.extensions.store.MTModelHeader header)
            || !modelId.equalsIgnoreCase(header.getUUID())) continue;
        if (selected.isPresent() && selected.get().equals(page)) {
          reopenModel(true);
        } else {
          activeShell.open(header);
          // The tab is shown first, since only the shown tab has the button for reading it again.
          javax.swing.Timer later = new javax.swing.Timer(400, e -> {
            if (!disposed && followChanges.isSelected()) reopenModel(true);
          });
          later.setRepeats(false);
          later.start();
        }
        return;
      }
      var headers = store.getCurrentWorkspace().findModelHeadersByUUID(java.util.List.of(modelId));
      try {
        if (headers.hasNext()) activeShell.open(headers.next());
      } finally {
        headers.dispose();
      }
    } catch (Exception ex) {
      appendSystem("Kunde inte visa den ändrade modellen: " + ex.getClass().getSimpleName()
          + (ex.getMessage() == null ? "" : " – " + ex.getMessage()));
    }
  }

  private void answerApproval(AgentClient.Decision decision) {
    CompletableFuture<AgentClient.Decision> pending = pendingApproval;
    if (pending != null) pending.complete(decision);
  }

  private void denyPendingApproval() {
    answerApproval(AgentClient.Decision.DENY);
  }

  private void setAllowChanges(boolean on) {
    allowChangesOn = on;
    allowChanges.setSelected(on);
  }

  /** Leaving a session ends what was approved in it, and a new session starts without approval. */
  private void endSessionApproval(String leftSession) {
    denyPendingApproval();
    boolean was = allowChangesOn;
    setAllowChanges(false);
    if (was && leftSession != null) revokeApproval(leftSession);
  }

  private void revokeApproval(String sid) {
    CompletableFuture.runAsync(() -> {
      try { client.revokeSessionApproval(sid); }
      catch (Exception ex) {
        SwingUtilities.invokeLater(() ->
            appendSystem("Kunde inte återkalla godkännandet. Starta en ny chatt för att vara säker."));
      }
    });
  }

  /** Asks about a change below the chat and waits for the answer. Runs off the Swing thread. */
  private AgentClient.Decision askApproval(AgentClient.ApprovalRequest request, java.util.List<String> approved) {
    if (disposed) return AgentClient.Decision.DENY;
    if (request.sessionApprovable() && allowChangesOn) {
      approved.add(request.tool());
      SwingUtilities.invokeLater(() -> appendSystem("Godkänt automatiskt: " + request.tool()));
      return AgentClient.Decision.APPROVE_SESSION;
    }
    CompletableFuture<AgentClient.Decision> answer = new CompletableFuture<>();
    pendingApproval = answer;
    SwingUtilities.invokeLater(() -> {
      approvalText.setText("JAIne vill köra " + request.tool() + ".\n"
          + (request.destructive() ? "Anropet tar bort eller låser upp något och kan inte ångras här.\n" : "")
          + "Utan svar inom " + Math.max(1, request.expiresInSeconds() / 60) + " minuter nekas det.\n\n"
          + request.arguments());
      approvalText.setCaretPosition(0);
      approveSessionButton.setVisible(request.sessionApprovable());
      approvalCard.setVisible(true);
      approvalCard.revalidate();
      appendSystem("JAIne väntar på din bekräftelse av " + request.tool() + " under chatten.");
    });
    AgentClient.Decision decision;
    try { decision = answer.get(request.expiresInSeconds() + 5L, java.util.concurrent.TimeUnit.SECONDS); }
    catch (Exception ex) { decision = AgentClient.Decision.DENY; }
    pendingApproval = null;
    AgentClient.Decision shown = decision;
    if (decision != AgentClient.Decision.DENY) approved.add(request.tool());
    SwingUtilities.invokeLater(() -> {
      approvalCard.setVisible(false);
      approvalCard.revalidate();
      if (shown == AgentClient.Decision.APPROVE_SESSION) setAllowChanges(true);
      appendSystem((shown == AgentClient.Decision.DENY ? "Nekat: "
          : shown == AgentClient.Decision.APPROVE_SESSION ? "Godkänt för sessionen: " : "Godkänt: ")
          + request.tool());
    });
    return decision;
  }

  /** Shows a grey hint in a box where nothing is chosen. */
  private static <T> javax.swing.ListCellRenderer<T> placeholderRenderer(String hint) {
    javax.swing.DefaultListCellRenderer base = new javax.swing.DefaultListCellRenderer();
    return (list, value, index, selected, focus) -> {
      java.awt.Component component =
          base.getListCellRendererComponent(list, value == null ? hint : value, index, selected, focus);
      if (value == null) component.setForeground(java.awt.Color.GRAY);
      return component;
    };
  }

  private static final java.util.prefs.Preferences PREFERENCES =
      java.util.prefs.Preferences.userNodeForPackage(JaineChatPanel.class);

  private static void rememberChoice(String providerId, String modelId) {
    try {
      PREFERENCES.put("provider", providerId);
      PREFERENCES.put("model", modelId);
    } catch (RuntimeException ignored) {
      // Not remembering is harmless.
    }
  }

  /** Fills the provider box with the providers the agent has switched on. */
  private void loadProviders() {
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    CompletableFuture.supplyAsync(() -> {
      try { return client.providers(target).stream().filter(AgentClient.AvailableProvider::enabled).toList(); }
      catch (Exception ex) { return java.util.List.<AgentClient.AvailableProvider>of(); }
    }).thenAccept(providers -> SwingUtilities.invokeLater(() -> {
      if (disposed || !target.isCurrent() || providers.isEmpty() || providerBox.getItemCount() > 0) return;
      String savedProvider = PREFERENCES.get("provider", null);
      String savedModel = PREFERENCES.get("model", null);
      AgentClient.AvailableProvider preferred = providers.stream()
          .filter(provider -> provider.id().equals(savedProvider)).findFirst().orElse(null);
      updatingBoxes = true;
      try {
        providers.forEach(providerBox::addItem);
        providerBox.setSelectedItem(preferred);
        if (preferred == null) providerBox.setSelectedIndex(-1);
      } finally { updatingBoxes = false; }
      // The last choice is filled in without signing in or starting a chat.
      if (preferred != null) selectProvider(preferred, true, savedModel);
    }));
  }

  /** A chosen provider is signed in to if it needs it, and its models fill the model box. */
  private void selectProvider(AgentClient.AvailableProvider provider) {
    selectProvider(provider, false, null);
  }

  private void selectProvider(AgentClient.AvailableProvider provider, boolean quiet, String preferredModelId) {
    if (!busy.compareAndSet(false, true)) return;
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    long version = selectionVersion.incrementAndGet();
    setBusyUi(true);
    updatingBoxes = true;
    try { modelBox.removeAllItems(); } finally { updatingBoxes = false; }
    if (provider.requiresLogin() && !quiet) appendSystem("Slutför inloggningen i sidan som öppnas.");
    CompletableFuture.supplyAsync(() -> {
      try {
        if (provider.requiresLogin()) {
          String initialStatus = client.providerLoginStatus(target, provider.id());
          // A remembered choice never starts a sign-in by itself.
          if (quiet && !"ready".equals(initialStatus)) return java.util.List.<AgentClient.AvailableModel>of();
          if (!"ready".equals(initialStatus) && !"pending".equals(initialStatus))
            client.beginProviderLogin(target, provider.id());
          boolean ready = "ready".equals(initialStatus);
          for (int i = 0; i < 300 && !ready; i++) {
            Thread.sleep(1000);
            if (!target.isCurrent() || version != selectionVersion.get())
              throw new IOException("Valet ändrades");
            String status = client.providerLoginStatus(target, provider.id());
            if ("ready".equals(status)) ready = true;
            else if ("failed".equals(status)) throw new IOException("Inloggningen misslyckades");
          }
          if (!ready) throw new IOException("Inloggningen tog för lång tid");
        }
        return client.providerModels(target, provider.id());
      } catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((models, error) -> SwingUtilities.invokeLater(() -> {
      finishOperation();
      if (disposed || !target.isCurrent() || version != selectionVersion.get()) return;
      if (error != null || models == null || models.isEmpty()) {
        if (!quiet) appendSystem("Inloggningen eller hämtningen av modeller misslyckades.");
        return;
      }
      AgentClient.AvailableModel preferredModel = models.stream()
          .filter(model -> model.id().equals(preferredModelId)).findFirst().orElse(null);
      updatingBoxes = true;
      try {
        models.forEach(modelBox::addItem);
        modelBox.setSelectedItem(preferredModel);
        if (preferredModel == null) modelBox.setSelectedIndex(-1);
      } finally { updatingBoxes = false; }
    }));
  }

  /** A chosen model starts a new chat with it. */
  private void startSession(AgentClient.AvailableProvider provider, AgentClient.AvailableModel model) {
    startSession(provider, model, null);
  }

  /** In a running chat the model is changed within the provider; another provider starts a new chat. */
  private void changeModel(AgentClient.AvailableProvider provider, AgentClient.AvailableModel model) {
    applyPendingContextChange();
    String sid = sessionId;
    String previous = sessionModelId;
    String repo = sessionRepositoryId;
    if (sid == null || previous == null || repo == null || !provider.id().equals(sessionProvider)) {
      startSession(provider, model);
      return;
    }
    if (model.id().equals(previous)) return;
    if (!busy.compareAndSet(false, true)) return;
    long generation = contextGeneration.get();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      try { return client.selectModel(sid, provider.id(), model.id()); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((response, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      finishOperation();
      if (!sameSession(generation, sid, repo)) return;
      if (error != null || response == null || !model.id().equals(response.model())) {
        updatingBoxes = true;
        try {
          for (int i = 0; i < modelBox.getItemCount(); i++)
            if (modelBox.getItemAt(i).id().equals(previous)) modelBox.setSelectedIndex(i);
        } finally { updatingBoxes = false; }
        appendSystem("Modellen kunde inte bytas.");
        return;
      }
      sessionModelId = model.id();
      modelLabel.setText("Modell: " + provider + " / " + model);
      appendSystem("Modell: " + model + ".");
      rememberChoice(provider.id(), model.id());
    }));
  }

  private void startSession(AgentClient.AvailableProvider provider, AgentClient.AvailableModel model,
      Runnable afterCreated) {
    applyPendingContextChange();
    RepositoryContext repo = currentRepository();
    if (repo == null) {
      appendSystem("Ett aktivt repo krävs för att skapa en session.");
      return;
    }
    if (!busy.compareAndSet(false, true)) return;
    long generation = contextGeneration.get();
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      try { return client.createProviderSession(target, repo.id(), provider.id(), model.id(),
          () -> providerStartEpochCurrent(generation, repo, target)); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((created, createError) -> SwingUtilities.invokeLater(() -> {
      if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
      finishOperation();
      if (createError != null || created == null) {
        appendSystem("Kunde inte skapa chatten med den modellen.");
        return;
      }
      // A choice made before the first message carries over to the new chat.
      boolean keepChoice = sessionId == null && allowChangesOn;
      endSessionApproval(sessionId);
      if (keepChoice) setAllowChanges(true);
      sessionId = created.sessionId();
      sessionProvider = created.provider();
      sessionModelId = created.model();
      sessionRepositoryId = repo.id();
      modelGeneration.incrementAndGet();
      projectGeneration.incrementAndGet();
      clearChatSource();
      modelLabel.setText("Modell: " + created.provider() + " / " + created.model());
      projectLabel.setText("Projekt: ingen koppling");
      history.setText("");
      appendSystem("Ny chatt med " + created.model() + ".");
      rememberChoice(provider.id(), model.id());
      if (afterCreated != null) afterCreated.run();
    }));
  }

  /** Shows whether the agent answers and, if it does, whether it has a connection to 2c8. */
  private void refreshAgentStatus() {
    refreshAgentStatus(0);
  }

  /** While the agent connects by itself the status is looked at again, a few times. */
  private void refreshAgentStatus(int attempt) {
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    CompletableFuture.runAsync(
        () -> {
          boolean ok = client.healthOk();
          String detail = "";
          boolean connecting = false;
          if (ok) {
            try {
              AgentClient.AgentSettings settings = client.settings(target);
              connecting = "starting".equals(settings.twoC8State());
              detail = settings.twoC8Connected() ? ", 2c8 anslutet"
                  : connecting ? ", ansluter till 2c8 …"
                  : ", 2c8 inte anslutet (ange adress och nyckel i JAIne-webben)";
            } catch (Exception ignored) {
              // An older agent has no settings; it is then configured where it runs.
            }
          }
          String text = ok ? "Agent: ansluten" + detail : "Agent: ej nåbar";
          boolean again = connecting && attempt < 30;
          SwingUtilities.invokeLater(() -> {
            if (disposed || !target.isCurrent()) return;
            status.setText(text);
            if (ok && isShowing() && providerBox.getItemCount() == 0) loadProviders();
            if (again) {
              javax.swing.Timer timer = new javax.swing.Timer(2000, e -> {
                if (!disposed && target.isCurrent()) refreshAgentStatus(attempt + 1);
              });
              timer.setRepeats(false);
              timer.start();
            }
          });
        });
  }

  private void refreshContextLabel() {
    RepositoryContext context = currentRepository();
    contextLabel.setText(
        "Repo: "
            + (context == null ? "(inget aktivt repo)"
                : (context.name().isBlank() ? "(okänt namn)" : context.name()) + " [" + context.id() + "]")
            + "  |  Agent: konfigurerad");
  }

  private record RepositoryContext(String id, String name) {}
  private record ModelRead(AgentClient.ModelSelection selection, boolean ok, int status) {}
  private record ModelOptions(ModelRead current, AgentClient.Provider provider, int errorStatus) {}
  private record ModelUpdate(ModelRead current, int postStatus, boolean postOk) {}
  private record ProjectRead(String id, boolean ok, int status) {}
  private record ProjectOptions(ProjectRead current, java.util.List<AgentClient.Project> projects, int status) {}
  private record ProjectUpdate(ProjectRead current, int postStatus, boolean postOk) {}
  private record ArtifactContext(long generation, String sessionId, String repo, long projectVersion,
      AgentClient.AgentTarget target, String projectId) {}
  private record SelectedChatSource(ArtifactContext context, String sourceId) {}
  private enum SourceConsent {
    CANCEL, CONFIRM;
    @Override public String toString() { return this == CANCEL ? "Avbryt" : "Välj för nästa omgång"; }
  }
  private record SourceImportContext(long generation, String sessionId, String repo, long projectVersion,
      AgentClient.AgentTarget target, String projectId) {}
  private record PendingSourceImport(String repo, AgentClient.SourceImportAttempt attempt) {}
  private record SourceImportOutcome(AgentClient.Source source, Exception error, boolean putAttempted) {}
  private enum NextArtifactPage {
    INSTANCE;
    @Override public String toString() { return "Visa fler artefakter…"; }
  }
  private enum NextSourcePage {
    INSTANCE;
    @Override public String toString() { return "Visa fler källor…"; }
  }
  private enum OlderPage {
    INSTANCE;
    @Override public String toString() { return "Visa äldre revisioner…"; }
  }
  private enum CreationState { SUCCESS, NO_POST, REJECTED, UNKNOWN }
  private record CreationResult(CreationState state, AgentClient.Project project, String message) {}

  private void abandonProject() {
    applyPendingContextChange();
    if (pendingCreation == null || !busy.compareAndSet(false, true)) return;
    setBusyUi(true);
    long generation = contextGeneration.get();
    String sid = sessionId;
    RepositoryContext context = currentRepository();
    if (abandonConfirmation.test(this) && sameCreationContext(generation, sid, context)) {
      pendingCreation = null;
      pendingUncertain = false;
      createProject.setText("Skapa projekt");
      appendSystem("Försöket har övergetts. Ett nytt försök kan skapa en dubblett.");
    }
    finishOperation();
  }

  private void createProject() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    setBusyUi(true);
    long generation = contextGeneration.get();
    String sid = sessionId;
    RepositoryContext context = currentRepository();
    String chosen = projectCreationDialog.choose(this, pendingCreation != null);
    if (chosen == null || !sameCreationContext(generation, sid, context)) {
      finishOperation();
      return;
    }
    if (pendingCreation == null) {
      try {
        pendingCreation = AgentClient.ProjectCreation.start(chosen);
      } catch (IllegalArgumentException ex) {
        appendSystem(ex.getMessage());
        finishOperation();
        return;
      }
    }
    AgentClient.ProjectCreation attempt = pendingCreation;
    CompletableFuture.supplyAsync(() -> {
      try {
        AgentClient.Project project = client.createProject(attempt,
            () -> contextGeneration.get() == generation);
        return new CreationResult(CreationState.SUCCESS, project, "");
      } catch (AgentClient.PreflightException ex) {
        return new CreationResult(CreationState.NO_POST, null, ex.getMessage());
      } catch (AgentClient.ApiException ex) {
        int code = ex.status();
        String message = switch (code) {
          case 400 -> "Agenten avvisade projektdefinitionen eller nyckeln (HTTP 400).";
          case 401 -> "Agenten avvisade autentiseringen (HTTP 401).";
          case 409 -> "Nyckeln används redan för en annan projektdefinition (HTTP 409).";
          default -> "Agenten svarade HTTP " + code + ".";
        };
        return new CreationResult(code == 400 || code == 401 || code == 409
            ? CreationState.REJECTED : CreationState.UNKNOWN, null, message);
      } catch (Exception ignored) {
        return new CreationResult(CreationState.UNKNOWN, null, "");
      }
    }).whenComplete((result, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      CreationResult outcome = error != null || result == null
          ? new CreationResult(CreationState.UNKNOWN, null, "") : result;
      boolean sameContext = sameCreationContext(generation, sid, context);
      if (!sameContext) {
        if (outcome.state() == CreationState.UNKNOWN || outcome.state() == CreationState.SUCCESS)
          pendingUncertain = true;
        createProject.setText("Återuppta projekt");
        finishOperation();
        return;
      }
      if (outcome.state() == CreationState.SUCCESS) {
        pendingCreation = null;
        pendingUncertain = false;
        createProject.setText("Skapa projekt");
        appendSystem("Lokalt JAIne-projekt skapat: " + outcome.project().name() + " [" + outcome.project().id()
            + "]. Ingen session eller 2c8-koppling skapades.");
      } else if (outcome.state() == CreationState.NO_POST || outcome.state() == CreationState.REJECTED) {
        appendSystem(outcome.message());
        if (!pendingUncertain) {
          pendingCreation = null;
          createProject.setText("Skapa projekt");
        } else {
          createProject.setText("Återuppta projekt");
          appendSystem("Ett tidigare försöks utfall är fortfarande okänt; återuppta eller överge uttryckligen.");
        }
      } else {
        pendingUncertain = true;
        createProject.setText("Återuppta projekt");
        appendSystem(outcome.message() + " Projektskapandets utfall är okänt. Återuppta med samma nyckel; "
            + "stäng inte panelen innan utfallet är bekräftat.");
      }
      finishOperation();
    }));
  }

  private boolean sameCreationContext(long generation, String sid, RepositoryContext context) {
    return !disposed && generation == contextGeneration.get() && generation == displayedContextGeneration
        && java.util.Objects.equals(sid, sessionId)
        && java.util.Objects.equals(context, currentRepository());
  }

  private ProjectRead readProject(String sid) {
    try {
      return new ProjectRead(client.readProject(sid), true, 200);
    } catch (AgentClient.ApiException ex) {
      return new ProjectRead(null, false, ex.status());
    } catch (Exception ex) {
      return new ProjectRead(null, false, 0);
    }
  }

  private void showProject(ProjectRead read) {
    projectLabel.setText(!read.ok() ? "Projekt: okänt (kunde inte läsa sessionen)"
        : read.id() == null ? "Projekt: ingen koppling" : "Projekt: " + read.id());
  }

  private void refreshSessionProject(long generation, String sid, String repo) {
    long version = projectGeneration.incrementAndGet();
    projectLabel.setText("Projekt: läser sessionen…");
    CompletableFuture.supplyAsync(() -> readProject(sid)).whenComplete((read, error) ->
        SwingUtilities.invokeLater(() -> {
          if (!sameSession(generation, sid, repo) || projectGeneration.get() != version) return;
          showProject(error == null && read != null ? read : new ProjectRead(null, false, 0));
        }));
  }

  private boolean sameArtifactContext(ArtifactContext context) {
    return sameSession(context.generation(), context.sessionId(), context.repo())
        && projectGeneration.get() == context.projectVersion() && context.target().isCurrent();
  }

  private void verifyProjectBinding(ArtifactContext context) throws Exception {
    if (!context.projectId().equals(client.artifactProject(context.target(), context.sessionId())))
      throw new java.io.IOException("Projektkopplingen har ändrats");
  }

  private <T> void artifactOperation(ArtifactContext context, java.util.concurrent.Callable<T> operation,
      java.util.function.Consumer<T> success) {
    CompletableFuture.supplyAsync(() -> {
      try { return operation.call(); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((value, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameArtifactContext(context)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        if (cause instanceof AgentClient.LegacyArtifactListException) {
          appendSystem(cause.getMessage()); finishOperation(); return;
        }
        if (cause instanceof java.net.http.HttpTimeoutException) {
          appendSystem("Agenten svarade inte inom tidsgränsen för projektartefakter.");
          finishOperation(); return;
        }
        if (cause instanceof AgentClient.ArtifactTransportException) {
          appendSystem("Anslutningen till agenten misslyckades vid läsning av projektartefakter.");
          finishOperation(); return;
        }
        int status = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        appendSystem("Kunde inte läsa projektartefakter" + apiStatus(status)
            + ". Kontrollera anslutning, koppling, agentversion och lagring.");
        finishOperation(); return;
      }
      success.accept(value);
    }));
  }

  private void browseArtifacts() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext repo = currentRepository();
    String sid = sessionId;
    if (sid == null || repo == null || !repo.id().equals(sessionRepositoryId)) {
      appendSystem("En session med projektkoppling krävs för att läsa artefakter.");
      busy.set(false); return;
    }

    long version = projectGeneration.incrementAndGet();
    ArtifactContext context = new ArtifactContext(contextGeneration.get(), sid, repo.id(), version,
        AgentClient.AgentTarget.current(), null);
    setBusyUi(true);
    artifactOperation(context, () -> client.artifactProject(context.target(), sid), project -> {
      if (project == null) {
        appendSystem("Sessionen har ingen projektkoppling."); finishOperation(); return;
      }
      ArtifactContext selectedContext = new ArtifactContext(context.generation(), sid, repo.id(), version,
          context.target(), project);
      browseArtifactListPage(selectedContext, null);
    });
  }

  private void browseArtifactListPage(ArtifactContext context, String after) {
    artifactOperation(context, () -> {
      verifyProjectBinding(context);
      return client.artifacts(context.target(), context.projectId(), after);
    }, page -> {
      if (page.legacy())
        appendSystem("Äldre agent: artefaktlistan stöder högst 512 namn och 128 KiB.");
      if (page.artifacts().isEmpty()) {
        appendSystem(after == null ? "Projektet har inga artefakter." : "Inga fler artefakter.");
        finishOperation(); return;
      }
      java.util.List<Object> choices = new java.util.ArrayList<>(page.artifacts());
      if (page.nextCursor() != null) choices.add(NextArtifactPage.INSTANCE);
      Object selected = withArtifactDialog(context, () -> artifactDialog.choose(this,
          "Projekt " + context.projectId() + "\nVälj artefakt (endast läsning):", choices.toArray()));
      if (!sameArtifactContext(context)) { finishOperation(); return; }
      if (selected == NextArtifactPage.INSTANCE && page.nextCursor() != null) {
        browseArtifactListPage(context, page.nextCursor()); return;
      }
      if (!(selected instanceof AgentClient.ArtifactSummary artifact)
          || !page.artifacts().contains(artifact)) { finishOperation(); return; }
      browseArtifactPage(context, artifact.name(), null, new java.util.HashSet<>());
    });
  }

  private boolean sameHistoryContext(long generation, RepositoryContext repo, AgentClient.AgentTarget target) {
    if (disposed) return false;
    RepositoryContext current = currentRepository();
    return generation == contextGeneration.get()
        && generation == displayedContextGeneration && current != null
        && repo.id().equalsIgnoreCase(current.id()) && target.isCurrent();
  }

  private void browseHistory() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    long generation = contextGeneration.get();
    RepositoryContext repo = currentRepository();
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    if (repo == null || !sameHistoryContext(generation, repo, target)) {
      appendSystem("Ett aktivt repo krävs för att läsa sessionshistorik.");
      busy.set(false); return;
    }
    setBusyUi(true);
    browseSessionPage(generation, repo, target, null, 0);
  }

  private void browseSessionPage(long generation, RepositoryContext repo, AgentClient.AgentTarget target,
      String after, int count) {
    String repositoryId = UUID.fromString(repo.id()).toString();
    CompletableFuture.supplyAsync(() -> {
      try { return client.repositorySessions(target, repositoryId, after); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((page, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      applyPendingContextChange();
      if (!sameHistoryContext(generation, repo, target)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        int code = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        if (after == null && code == 404) {
          appendSystem("Agenten saknar sessionsupptäckt. Ange ID manuellt; verifierad historik kräver ett nyare historik-API.");
          chooseManualHistory(generation, repo, target);
        } else {
          appendSystem("Kunde inte lista sessioner" + apiStatus(code) + ". Kontrollera agent och lagring.");
          finishOperation();
        }
        return;
      }
      int total = count + page.sessionIds().size();
      java.util.List<Object> choices = new java.util.ArrayList<>(page.sessionIds());
      if (page.nextCursor() != null && total < 5000) choices.add(NextSessionPage.INSTANCE);
      choices.add(ManualSession.INSTANCE);
      String message = (page.sessionIds().isEmpty() ? "Inga sessioner på denna sida."
          : "Välj en session för aktuellt repo (endast läsning):")
          + (page.nextCursor() != null && total >= 5000
              ? "\nVisningsgränsen 5 000 sessioner har nåtts." : "");
      Object selected = withHistoryDialog(generation, repo, target,
          () -> historyDialog.choosePage(this, message, choices.toArray()));
      if (!sameHistoryContext(generation, repo, target)) { finishOperation(); return; }
      if (selected == ManualSession.INSTANCE) { chooseManualHistory(generation, repo, target); return; }
      if (selected == NextSessionPage.INSTANCE && page.nextCursor() != null && total < 5000) {
        browseSessionPage(generation, repo, target, page.nextCursor(), total); return;
      }
      if (selected instanceof String sid && page.sessionIds().contains(sid)) {
        readHistory(generation, repo, target, sid); return;
      }
      finishOperation();
    }));
  }

  private void chooseManualHistory(long generation, RepositoryContext repo, AgentClient.AgentTarget target) {
    String sid = withHistoryDialog(generation, repo, target, () -> historyDialog.choose(this, sessionId));
    if (sid == null || sid.isBlank() || !sameHistoryContext(generation, repo, target)) {
      finishOperation(); return;
    }
    readHistory(generation, repo, target, sid);
  }

  private void readHistory(long generation, RepositoryContext repo, AgentClient.AgentTarget target, String sid) {
    readHistoryPage(generation, repo, target, sid, null, 0);
  }

  private void readHistoryPage(long generation, RepositoryContext repo, AgentClient.AgentTarget target,
      String sid, String after, int count) {
    String repositoryId = UUID.fromString(repo.id()).toString();
    CompletableFuture.supplyAsync(() -> {
      try {
        if (disposed || generation != contextGeneration.get() || !target.isCurrent())
          throw new java.io.IOException("Kontexten har ändrats");
        return client.repositoryHistoryPage(target, sid, repositoryId, after);
      } catch (Exception ex) {
        throw new java.util.concurrent.CompletionException(ex);
      }
    }).whenComplete((page, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      applyPendingContextChange();
      if (!sameHistoryContext(generation, repo, target)) {
        finishOperation(); return;
      }
      if (error != null) {
        Throwable cause = error.getCause();
        int code = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        if (after == null && code == 404) {
          readLegacyHistory(generation, repo, target, sid); return;
        }
        appendSystem("Kunde inte läsa verifierad sessionshistorik" + apiStatus(code)
            + ". Sessionen kan ha förfallit eller markören vara ogiltig. Starta en ny läsning.");
        finishOperation(); return;
      }
      int total = count + page.turns().size();
      boolean hasNext = page.nextCursor() != null && total < 256;
      String heading = (total == 0 ? "Historiken är tom." : "Sparade meddelanden " + (count + 1) + "–" + total
          + "; text kan vara avkortad.") + " Sidorna är inte en gemensam ögonblicksbild.\n"
          + "Sessionen kan ändras eller förfalla; börja om för en ny genomgång."
          + (page.nextCursor() != null && !hasNext ? "\nVisningsgränsen 256 meddelanden har nåtts." : "")
          + "\n\n";
      Boolean next = withHistoryDialog(generation, repo, target,
          () -> historyDialog.showPage(this, formatHistory(heading, page.turns()), hasNext));
      if (!sameHistoryContext(generation, repo, target)) { finishOperation(); return; }
      if (Boolean.TRUE.equals(next) && hasNext) {
        readHistoryPage(generation, repo, target, sid, page.nextCursor(), total); return;
      }
      finishOperation();
    }));
  }

  private void readLegacyHistory(long generation, RepositoryContext repo, AgentClient.AgentTarget target, String sid) {
    String repositoryId = UUID.fromString(repo.id()).toString();
    CompletableFuture.supplyAsync(() -> {
      try {
        if (disposed || generation != contextGeneration.get() || !target.isCurrent())
          throw new java.io.IOException("Kontexten har ändrats");
        return client.repositoryHistory(target, sid, repositoryId);
      } catch (Exception ex) {
        throw new java.util.concurrent.CompletionException(ex);
      }
    }).whenComplete((turns, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      applyPendingContextChange();
      if (!sameHistoryContext(generation, repo, target)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        int code = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        appendSystem("Kunde inte läsa verifierad sessionshistorik" + apiStatus(code)
            + ". Sessionen kan saknas, ha förfallit, tillhöra ett annat repo eller kräva en nyare agent.");
      } else {
        showHistory(generation, repo, target, formatHistory(
            "Äldre historik-API: högst de senaste 16 meddelandena; text kan vara avkortad.\n\n", turns));
      }
      finishOperation();
    }));
  }

  private static String formatHistory(String heading, java.util.List<AgentClient.HistoryTurn> turns) {
    StringBuilder text = new StringBuilder(heading);
    for (AgentClient.HistoryTurn turn : turns)
      text.append(turn.role().equals("user") ? "Du: " : "JAIne:\n")
          .append(turn.content()).append("\n\n");
    return text.toString();
  }

  private void showHistory(long generation, RepositoryContext repo, AgentClient.AgentTarget target, String text) {
    withHistoryDialog(generation, repo, target, () -> { historyDialog.show(this, text); return null; });
  }

  private <T> T withHistoryDialog(long generation, RepositoryContext repo, AgentClient.AgentTarget target,
      java.util.function.Supplier<T> action) {
    historyDialogOpen = true;
    Timer guard = new Timer(100, e -> {
      if (!sameHistoryContext(generation, repo, target)) closeHistoryDialog();
    });
    guard.start();
    try {
      if (!sameHistoryContext(generation, repo, target)) return null;
      T result = action.get();
      return historyDialogOpen && sameHistoryContext(generation, repo, target) ? result : null;
    } finally {
      guard.stop();
      closeHistoryDialog();
    }
  }

  private void closeHistoryDialog() {
    if (historyDialogOpen) {
      historyDialogOpen = false;
      historyDialog.close();
    }
  }

  private <T> T withArtifactDialog(ArtifactContext context, java.util.function.Supplier<T> action) {
    artifactDialogOpen = true;
    Timer guard = new Timer(100, e -> {
      if (!sameArtifactContext(context)) closeArtifactDialog();
    });
    guard.start();
    try {
      if (!sameArtifactContext(context)) return null;
      T result = action.get();
      return artifactDialogOpen && sameArtifactContext(context) ? result : null;
    } finally {
      guard.stop();
      closeArtifactDialog();
    }
  }

  private void closeArtifactDialog() {
    if (artifactDialogOpen) {
      artifactDialogOpen = false;
      artifactDialog.close();
    }
  }

  private <T> T withSourceDialog(ArtifactContext context, java.util.function.Supplier<T> action) {
    sourceDialogOpen = true;
    Timer guard = new Timer(100, e -> {
      if (!sameSourceContext(context)) closeSourceDialog();
    });
    guard.start();
    try {
      if (!sameSourceContext(context)) return null;
      T result = action.get();
      return sourceDialogOpen && sameSourceContext(context) ? result : null;
    } finally {
      guard.stop();
      closeSourceDialog();
    }
  }

  private void closeSourceDialog() {
    if (sourceDialogOpen) {
      sourceDialogOpen = false;
      sourceDialog.close();
    }
  }

  private void browseArtifactPage(ArtifactContext context, String name, String before, java.util.Set<String> seen) {
    if (seen.size() >= 5000) {
      appendSystem("Visningsgränsen på 5 000 revisioner har nåtts."); finishOperation(); return;
    }
    artifactOperation(context, () -> {
      verifyProjectBinding(context);
      return client.artifactHistory(context.target(), context.projectId(), name, before);
    }, page -> {
      if (page.revisions().stream().anyMatch(seen::contains)) {
        appendSystem("Agenten returnerade en ogiltig revisionshistorik."); finishOperation(); return;
      }
      seen.addAll(page.revisions());
      java.util.List<Object> choices = new java.util.ArrayList<>(page.revisions());
      if (page.nextCursor() != null) choices.add(OlderPage.INSTANCE);
      Object selected = withArtifactDialog(context, () -> artifactDialog.choose(this,
          "Projekt " + context.projectId() + " / " + name
              + "\nVälj revision (nyast först):", choices.toArray()));
      if (!sameArtifactContext(context) || selected == null) { finishOperation(); return; }
      if (selected == OlderPage.INSTANCE && page.nextCursor() != null) {
        browseArtifactPage(context, name, page.nextCursor(), seen); return;
      }
      if (!(selected instanceof String revision) || !page.revisions().contains(revision)) {
        finishOperation(); return;
      }
      artifactOperation(context, () -> {
        verifyProjectBinding(context);
        return client.artifactRevision(context.target(), context.projectId(), name, revision);
      }, artifact -> {
        withArtifactDialog(context, () -> { artifactDialog.show(this, artifact); return null; });
        finishOperation();
      });
    });
  }

  private boolean sameSourceImportContext(SourceImportContext context) {
    return sameSession(context.generation(), context.sessionId(), context.repo())
        && projectGeneration.get() == context.projectVersion() && context.target().isCurrent();
  }

  private boolean sourceImportEpochCurrent(SourceImportContext context) {
    if (SwingUtilities.isEventDispatchThread()) return sameSourceImportContext(context);
    boolean[] current = {false};
    try {
      SwingUtilities.invokeAndWait(() -> current[0] = sameSourceImportContext(context));
      return current[0];
    } catch (InterruptedException ex) {
      Thread.currentThread().interrupt();
      return false;
    } catch (java.lang.reflect.InvocationTargetException ex) {
      return false;
    }
  }

  private <T> void sourceImportRead(SourceImportContext context, java.util.concurrent.Callable<T> operation,
      java.util.function.Consumer<T> success) {
    CompletableFuture.supplyAsync(() -> {
      try { return operation.call(); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((value, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameSourceImportContext(context)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        int status = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        appendSystem("Kunde inte verifiera projektkopplingen inför källimport" + apiStatus(status)
            + ". Ingen import skickades.");
        finishOperation(); return;
      }
      success.accept(value);
    }));
  }

  private void importSource() {
    applyPendingContextChange();
    if (pendingSourceImport != null) { retrySourceImport(); return; }
    if (!busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext repo = currentRepository();
    String sid = sessionId;
    if (sid == null || repo == null || !repo.id().equals(sessionRepositoryId)) {
      appendSystem("En aktiv session i det kopplade projektets repo krävs för att importera en källa.");
      busy.set(false); return;
    }
    long version = projectGeneration.incrementAndGet();
    SourceImportContext context = new SourceImportContext(contextGeneration.get(), sid, repo.id(), version,
        AgentClient.AgentTarget.current(), null);
    setBusyUi(true);
    sourceImportRead(context, () -> client.artifactProject(context.target(), sid), project -> {
      if (project == null) {
        appendSystem("Sessionen saknar projektkoppling; ingen källimport skickades.");
        finishOperation(); return;
      }
      chooseSourceFile(new SourceImportContext(context.generation(), sid, repo.id(), version,
          context.target(), project));
    });
  }

  private void chooseSourceFile(SourceImportContext context) {
    Path file = withSourceImportDialog(context,
        () -> sourceImportDialog.chooseFile(this, context.projectId()));
    if (!sameSourceImportContext(context) || file == null) { finishOperation(); return; }
    CompletableFuture.supplyAsync(() -> {
      try { return AgentClient.readLocalSource(file); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((text, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameSourceImportContext(context)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        if (cause instanceof AgentClient.SourceFileException) appendSystem(cause.getMessage());
        else appendSystem("Den valda källfilen kunde inte läsas.");
        finishOperation(); return;
      }
      int byteLength = text.getBytes(java.nio.charset.StandardCharsets.UTF_8).length;
      Path fileName = file.getFileName();
      String shownName = fileName == null ? "vald fil" : fileName.toString();
      boolean confirmed = Boolean.TRUE.equals(withSourceImportDialog(context, () ->
          sourceImportDialog.confirmImport(this, shownName, byteLength, context.projectId())));
      if (!confirmed || !sameSourceImportContext(context)) { finishOperation(); return; }
      try {
        AgentClient.SourceImportAttempt attempt =
            AgentClient.SourceImportAttempt.create(context.target(), context.projectId(), text);
        pendingSourceImport = new PendingSourceImport(context.repo(), attempt);
        pendingSourceImportUnknown = false;
        refreshSourceImportControls();
        sendSourceImport(context, attempt);
      } catch (IllegalArgumentException ex) {
        appendSystem("Källfilen överskrider gränsen eller är ogiltig. Inget skickades.");
        finishOperation();
      }
    }));
  }

  private void retrySourceImport() {
    PendingSourceImport pending = pendingSourceImport;
    if (pending == null || !busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext repo = currentRepository();
    String sid = sessionId;
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    if (repo == null || sid == null || !repo.id().equals(sessionRepositoryId)
        || !repo.id().equals(pending.repo())) {
      appendSystem("Importförsöket behålls. Återuppta endast i samma repo och med en session kopplad till samma projekt.");
      busy.set(false); return;
    }
    if (!target.equals(pending.attempt().target())) {
      appendSystem("Agentadress eller token har ändrats. Ingen PUT skickades; återställ ursprunglig konfiguration "
          + "innan du återupptar. Samma adress och token bevisar inte samma lagring.");
      busy.set(false); return;
    }
    long version = projectGeneration.incrementAndGet();
    SourceImportContext context = new SourceImportContext(contextGeneration.get(), sid, repo.id(), version,
        target, pending.attempt().projectId());
    setBusyUi(true);
    sourceImportRead(context, () -> client.artifactProject(target, sid), project -> {
      if (!pending.attempt().projectId().equals(project)) {
        appendSystem("Aktuell session är inte kopplad till importens ursprungliga projekt. Försöket behålls; "
            + "ingen PUT skickades.");
        finishOperation(); return;
      }
      int bytes = pending.attempt().text().getBytes(java.nio.charset.StandardCharsets.UTF_8).length;
      boolean confirmed = Boolean.TRUE.equals(withSourceImportDialog(context,
          () -> sourceImportDialog.confirmRetry(this, pending.attempt().sourceId(), bytes,
              pendingSourceImportUnknown)));
      if (!confirmed || !sameSourceImportContext(context) || pendingSourceImport != pending) {
        finishOperation(); return;
      }
      sendSourceImport(context, pending.attempt());
    });
  }

  private void sendSourceImport(SourceImportContext context, AgentClient.SourceImportAttempt attempt) {
    CompletableFuture.supplyAsync(() -> {
      try {
        String linked = client.artifactProject(context.target(), context.sessionId());
        if (!context.projectId().equals(linked))
          return new SourceImportOutcome(null, new AgentClient.SourceImportPreflightException(), false);
      } catch (Exception ex) {
        return new SourceImportOutcome(null, ex, false);
      }
      try {
        AgentClient.Source source = client.putSource(attempt, () -> sourceImportEpochCurrent(context));
        return new SourceImportOutcome(source, null, true);
      } catch (AgentClient.SourceImportPreflightException ex) {
        return new SourceImportOutcome(null, ex, false);
      } catch (Exception ex) {
        return new SourceImportOutcome(null, ex, true);
      }
    }).whenComplete((outcome, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      SourceImportOutcome result = error == null && outcome != null
          ? outcome : new SourceImportOutcome(null, new java.io.IOException(), true);
      if (!sameSourceImportContext(context)) {
        if (result.putAttempted()) pendingSourceImportUnknown = true;
        refreshSourceImportControls();
        finishOperation();
        return;
      }
      if (result.error() != null) {
        if (result.putAttempted()) pendingSourceImportUnknown = true;
        if (result.error() instanceof AgentClient.SourceImportPreflightException) {
          appendSystem("Projektkoppling, agent eller kontext ändrades före PUT. Ingen överföring gjordes; "
              + "samma försök behålls.");
        } else {
          int status = result.error() instanceof AgentClient.ApiException api ? api.status() : 0;
          if (status == 409) {
            appendSystem("Käll-UUID:n krockade med annat innehåll (HTTP 409). Försöket behålls; skapa inte ett nytt ID.");
          } else {
            appendSystem("Importens utfall är okänt" + apiStatus(status)
                + ". Försöket behålls med samma UUID och exakt samma innehåll; återuppta endast om samma lagring "
                + "är säkerställd.");
          }
        }
        finishOperation(); return;
      }
      if (pendingSourceImport == null || pendingSourceImport.attempt() != attempt) {
        finishOperation(); return;
      }
      pendingSourceImport = null;
      pendingSourceImportUnknown = false;
      refreshSourceImportControls();
      appendSystem("Källa importerad till projekt " + attempt.projectId() + " med UUID "
          + attempt.sourceId() + ". Ingen modell- eller 2c8-skrivning gjordes.");
      finishOperation();
    }));
  }

  private void abandonSourceImport() {
    applyPendingContextChange();
    PendingSourceImport pending = pendingSourceImport;
    if (pending == null || !busy.compareAndSet(false, true)) return;
    setBusyUi(true);
    long generation = contextGeneration.get();
    boolean confirmed = Boolean.TRUE.equals(withSourceImportAbandonDialog(generation,
        () -> sourceImportDialog.confirmAbandon(this, pending.attempt().sourceId())));
    if (confirmed && !disposed && generation == contextGeneration.get() && pendingSourceImport == pending) {
      pendingSourceImport = null;
      pendingSourceImportUnknown = false;
      refreshSourceImportControls();
      appendSystem("Lokalt importförsök övergivet. Ingen eventuell sparad källa raderas; ett nytt försök kan skapa en dubblett.");
    }
    finishOperation();
  }

  private <T> T withSourceImportDialog(SourceImportContext context, java.util.function.Supplier<T> action) {
    sourceImportDialogOpen = true;
    Timer guard = new Timer(100, e -> {
      if (!sameSourceImportContext(context)) closeSourceImportDialog();
    });
    guard.start();
    try {
      if (!sameSourceImportContext(context)) return null;
      T result = action.get();
      return sourceImportDialogOpen && sameSourceImportContext(context) ? result : null;
    } finally {
      guard.stop();
      closeSourceImportDialog();
    }
  }

  private <T> T withSourceImportAbandonDialog(long generation, java.util.function.Supplier<T> action) {
    sourceImportDialogOpen = true;
    Timer guard = new Timer(100, e -> {
      if (disposed || generation != contextGeneration.get()) closeSourceImportDialog();
    });
    guard.start();
    try {
      if (disposed || generation != contextGeneration.get()) return null;
      T result = action.get();
      return sourceImportDialogOpen && !disposed && generation == contextGeneration.get() ? result : null;
    } finally {
      guard.stop();
      closeSourceImportDialog();
    }
  }

  private void closeSourceImportDialog() {
    if (sourceImportDialogOpen) {
      sourceImportDialogOpen = false;
      sourceImportDialog.close();
    }
  }

  private void refreshSourceImportControls() {
    importSource.setText(pendingSourceImport == null ? "Importera källa" : "Återuppta import");
    boolean on = busy.get();
    importSource.setEnabled(!on);
    abandonSourceImport.setEnabled(!on && pendingSourceImport != null);
  }

  private void chooseProject() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext context = currentRepository();
    String sid = sessionId;
    long generation = contextGeneration.get();
    if (sid == null || context == null || !context.id().equals(sessionRepositoryId)) {
      appendSystem("Skicka först ett meddelande för att skapa en session innan du väljer projekt.");
      busy.set(false);
      return;
    }
    projectGeneration.incrementAndGet();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      ProjectRead current = readProject(sid);
      if (!current.ok()) return new ProjectOptions(current, null, current.status());
      try {
        return new ProjectOptions(current, client.projects(), 200);
      } catch (AgentClient.ApiException ex) {
        return new ProjectOptions(current, null, ex.status());
      } catch (Exception ex) {
        return new ProjectOptions(current, null, 0);
      }
    }).whenComplete((options, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameSession(generation, sid, context.id())) { finishOperation(); return; }
      if (error != null || options == null) {
        showProject(new ProjectRead(null, false, 0));
        appendSystem("Kunde inte läsa projektinformationen från agenten.");
        finishOperation(); return;
      }
      showProject(options.current());
      if (!options.current().ok()) {
        appendSystem(options.status() == 404 ? "Sessionen finns inte längre. Starta en ny chatt."
            : "Kunde inte läsa sessionens projekt" + apiStatus(options.status()) + ".");
        finishOperation(); return;
      }
      if (options.projects() == null) {
        appendSystem("Kunde inte lista lokala projekt" + apiStatus(options.status()) + ".");
        finishOperation(); return;
      }
      if (options.projects().isEmpty()) {
        appendSystem("Det finns inga lokala JAIne-projekt.");
        finishOperation(); return;
      }
      AgentClient.Project initial = options.projects().stream()
          .filter(p -> p.id().equals(options.current().id())).findFirst().orElse(options.projects().get(0));
      Object chosen = projectChooser.choose(this,
          "Lokala JAIne-projekt för den aktuella sessionen:\n"
              + "Kopplingen är endast metadata och ändrar inte chatten, 2c8-repot eller behörigheter.",
          options.projects().toArray(), initial);
      if (!sameSession(generation, sid, context.id()) || chosen == null) {
        finishOperation(); return;
      }
      if (!(chosen instanceof AgentClient.Project project) || !options.projects().contains(project)) {
        finishOperation(); return;
      }
      if (options.current().id() != null) {
        appendSystem(options.current().id().equals(project.id())
            ? "Sessionen är redan kopplad till detta projekt."
            : "Sessionen har redan en projektkoppling och kan inte kopplas om.");
        finishOperation(); return;
      }
      CompletableFuture.supplyAsync(() -> {
        int postStatus = 0;
        boolean postOk = false;
        try {
          if (contextGeneration.get() != generation) return new ProjectUpdate(null, 0, false);
          postOk = project.id().equals(client.bindProject(sid, project.id()));
        } catch (AgentClient.ApiException ex) {
          postStatus = ex.status();
        } catch (Exception ignored) {
          // A failed request may still have reached the agent.
        }
        return new ProjectUpdate(readProject(sid), postStatus, postOk);
      }).whenComplete((update, updateError) -> SwingUtilities.invokeLater(() -> {
        if (disposed) return;
        finishOperation();
        if (!sameSession(generation, sid, context.id())) return;
        if (updateError != null || update == null || update.current() == null) {
          showProject(new ProjectRead(null, false, 0));
          appendSystem("Projektkopplingens utgång är okänd. Läs sessionens projekt igen.");
          return;
        }
        showProject(update.current());
        if (!update.current().ok()) {
          appendSystem("Projektkopplingens utgång är okänd" + apiStatus(update.postStatus())
              + "; sessionens koppling kunde inte läsas.");
        } else if (project.id().equals(update.current().id())) {
          appendSystem("Sessionens projektkoppling har bekräftats genom återläsning.");
        } else if (!update.postOk()) {
          appendSystem("Projektkopplingen avvisades eller har okänt utfall" + apiStatus(update.postStatus())
              + "; sessionens återlästa koppling visas.");
        } else {
          appendSystem("Sessionens faktiska projektkoppling skiljer sig från den begärda.");
        }
      }));
    }));
  }

  private boolean sameSourceContext(ArtifactContext context) {
    return sameSession(context.generation(), context.sessionId(), context.repo())
        && projectGeneration.get() == context.projectVersion() && context.target().isCurrent();
  }

  private <T> void sourceOperation(ArtifactContext context, java.util.concurrent.Callable<T> operation,
      java.util.function.Consumer<T> success) {
    CompletableFuture.supplyAsync(() -> {
      try { return operation.call(); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((value, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameSourceContext(context)) { finishOperation(); return; }
      if (error != null) {
        Throwable cause = error.getCause();
        if (cause instanceof java.net.http.HttpTimeoutException) {
          appendSystem("Agenten svarade inte inom tidsgränsen för projektkällor.");
          finishOperation(); return;
        }
        if (cause instanceof AgentClient.ArtifactTransportException) {
          appendSystem("Anslutningen till agenten misslyckades vid läsning av projektkällor.");
          finishOperation(); return;
        }
        if (cause instanceof AgentClient.SourceResponseTooLargeException) {
          appendSystem("Källsvaret överskred den tillåtna storleken.");
          finishOperation(); return;
        }
        int status = cause instanceof AgentClient.ApiException api ? api.status() : 0;
        if (status == 404) {
          appendSystem("Projektkällan saknas eller agenten saknar käll-API (HTTP 404). Äldre agenter stöder inte källbläddring.");
        } else {
          appendSystem("Kunde inte läsa projektkällor" + apiStatus(status)
              + ". Kontrollera anslutning, koppling, agentversion och lagring.");
        }
        finishOperation(); return;
      }
      success.accept(value);
    }));
  }

  private void browseSources() {
    browseSources(false);
  }

  private void browseChatSources() {
    browseSources(true);
  }

  private void browseSources(boolean forChat) {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext repo = currentRepository();
    String sid = sessionId;
    if (sid == null || repo == null || !repo.id().equals(sessionRepositoryId)) {
      appendSystem("En session med verifierad projektkoppling krävs för att läsa projektkällor.");
      busy.set(false); return;
    }

    long version = projectGeneration.incrementAndGet();
    ArtifactContext context = new ArtifactContext(contextGeneration.get(), sid, repo.id(), version,
        AgentClient.AgentTarget.current(), null);
    setBusyUi(true);
    sourceOperation(context, () -> client.artifactProject(context.target(), sid), project -> {
      if (project == null) {
        appendSystem("Sessionen har ingen projektkoppling."); finishOperation(); return;
      }
      ArtifactContext selectedContext = new ArtifactContext(context.generation(), sid, repo.id(), version,
          context.target(), project);
      browseSourceListPage(selectedContext, null, 0, forChat);
    });
  }

  private void browseSourceListPage(ArtifactContext context, String after, int count, boolean forChat) {
    sourceOperation(context, () -> {
      verifyProjectBinding(context);
      return client.sources(context.target(), context.projectId(), after);
    }, page -> {
      int total = count + page.sources().size();
      if (page.sources().isEmpty()) {
        appendSystem(after == null ? "Projektet har inga sparade källor." : "Inga fler projektkällor.");
        finishOperation(); return;
      }
      java.util.List<Object> choices = new java.util.ArrayList<>(page.sources());
      if (page.nextCursor() != null && total < 5000) choices.add(NextSourcePage.INSTANCE);
      String message = "Projekt " + context.projectId()
          + (forChat ? "\nVälj en källa att eventuellt använda i nästa meddelande (ingen text hämtas"
              : "\nVälj en sparad källa (endast läsning")
          + "; UUID-listan är inte en ögonblicksbild):";
      if (page.nextCursor() != null && total >= 5000)
        message += "\nVisningsgränsen 5 000 källor har nåtts.";
      String dialogMessage = message;
      Object selected = withSourceDialog(context,
          () -> sourceDialog.choose(this, dialogMessage, choices.toArray()));
      if (!sameSourceContext(context)) { finishOperation(); return; }
      if (selected == NextSourcePage.INSTANCE && page.nextCursor() != null && total < 5000) {
        browseSourceListPage(context, page.nextCursor(), total, forChat); return;
      }
      if (!(selected instanceof AgentClient.SourceSummary source) || !page.sources().contains(source)) {
        finishOperation(); return;
      }
      sourceOperation(context, () -> {
        verifyProjectBinding(context);
        if (forChat) return null;
        return client.source(context.target(), context.projectId(), source.sourceId());
      }, value -> {
        if (forChat) {
          Object consent = withSourceDialog(context, () -> sourceDialog.choose(this,
              "Källa " + source.sourceId() + "\nNästa meddelande skickas separat, utan verktyg, till vald modell"
                  + " även i standardläget; svaret är inte verifierat mot modelM8.\n"
                  + "Källtexten skickas till den valda providern och kan lämna datorn, exempelvis till GitHub Copilot.\n"
                  + "Lagringen läser hela källan (högst 1 MiB); högst 16 KiB läggs till i modellbegäran."
                  + " Tillägget gäller bara det meddelandet.\n"
                  + "Assistentens svar kan återge källan, sparas i historiken, ingå i senare modellkontext"
                  + " och påverka senare verktygsförfrågningar.\n"
                  + "Välj uttryckligen för att använda källan i nästa meddelande.",
              new Object[]{SourceConsent.CANCEL, SourceConsent.CONFIRM}));
          if (consent == SourceConsent.CONFIRM && sameSourceContext(context)) {
            selectedChatSource = new SelectedChatSource(context, source.sourceId());
            sourceLabel.setText("Källa för nästa omgång: " + source.sourceId());
            selectChatSource.setText("Rensa källval");
          }
          finishOperation(); return;
        }
        withSourceDialog(context, () -> { sourceDialog.show(this, value); return null; });
        finishOperation();
      });
    });
  }

  private ModelRead readModel(String sid) {
    try {
      return new ModelRead(client.readModel(sid), true, 200);
    } catch (AgentClient.ApiException ex) {
      return new ModelRead(null, false, ex.status());
    } catch (Exception ex) {
      return new ModelRead(null, false, 0);
    }
  }

  private void showModel(ModelRead read) {
    if (!read.ok()) {
      modelLabel.setText("Modell: okänd (kunde inte läsa sessionen)");
    } else if (read.selection() == null) {
      modelLabel.setText("Modell: inget sessionsval");
    } else {
      modelLabel.setText("Modell: " + read.selection().provider() + " / " + read.selection().model());
    }
  }

  private boolean sameSession(long generation, String sid, String repo) {
    RepositoryContext current = currentRepository();
    return !disposed && generation == contextGeneration.get() && generation == displayedContextGeneration
        && sid.equals(sessionId)
        && current != null && repo.equals(current.id());
  }

  private void clearChatSource() {
    selectedChatSource = null;
    sourceLabel.setText("Källa för nästa omgång: ingen");
    selectChatSource.setText("Välj källa för nästa omgång");
  }

  private boolean sourceEpochCurrent(ArtifactContext context) {
    if (SwingUtilities.isEventDispatchThread()) return sameSourceContext(context);
    boolean[] current = {false};
    try {
      SwingUtilities.invokeAndWait(() -> current[0] = sameSourceContext(context));
    } catch (Exception ex) {
      return false;
    }
    return current[0];
  }

  private void finishOperation() {
    busy.set(false);
    setBusyUi(false);
  }

  private void refreshSessionModel(long generation, String sid, String repo) {
    long modelVersion = modelGeneration.incrementAndGet();
    modelLabel.setText("Modell: läser sessionen…");
    CompletableFuture.supplyAsync(() -> readModel(sid)).whenComplete((read, error) ->
        SwingUtilities.invokeLater(() -> {
          if (!sameSession(generation, sid, repo) || modelGeneration.get() != modelVersion) return;
          showModel(error == null && read != null ? read : new ModelRead(null, false, 0));
          if (error == null && read != null && read.ok())
            sessionProvider = read.selection() == null ? null : read.selection().provider();
        }));
  }

  private boolean providerStartCurrent(long generation, RepositoryContext repo, AgentClient.AgentTarget target) {
    RepositoryContext current = currentRepository();
    return !disposed && generation == contextGeneration.get() && generation == displayedContextGeneration
        && current != null && repo.id().equals(current.id()) && target.isCurrent();
  }

  /** Opens the web view, where the 2c8 address and key and the sign-in to Copilot are set. */
  private void openWebView() {
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    JaineConfig.AgentConnection connection = JaineConfig.connection();
    String page = connection.baseUrl() + "/simple/";
    // Only the web mode of the agent has the web view and the shared settings.
    CompletableFuture.runAsync(() -> {
      boolean web;
      try { client.settings(target); web = true; }
      catch (Exception ex) { web = false; }
      boolean webMode = web;
      SwingUtilities.invokeLater(() -> {
        if (disposed || !target.isCurrent()) return;
        if (!webMode) {
          appendSystem("Webbvyn nåddes inte. Starta JAIne som webbläge (jaine-agent web) och försök igen, "
              + "eller använd Anslut agent om agenten körs på en annan dator.");
          return;
        }
        try {
          if (!java.awt.Desktop.isDesktopSupported()
              || !java.awt.Desktop.getDesktop().isSupported(java.awt.Desktop.Action.BROWSE))
            throw new UnsupportedOperationException();
          // The token goes in the part of the address that is not sent on, as the agent's own link does.
          java.awt.Desktop.getDesktop().browse(URI.create(page + "#"
              + java.net.URLEncoder.encode(connection.token(), java.nio.charset.StandardCharsets.UTF_8)));
        } catch (Exception ex) {
          appendSystem("Öppna " + page + " i webbläsaren. Länken med token skrev agenten ut när den startade.");
        }
      });
    });
  }

  /** Lists the chats the agent has saved for the active repo and continues the one that is chosen. */
  private void browseSavedChats() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    RepositoryContext repo = currentRepository();
    if (repo == null) {
      appendSystem("Ett aktivt repo krävs för att visa sparade chattar.");
      busy.set(false);
      return;
    }
    long generation = contextGeneration.get();
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      try { return client.savedChats(target, repo.id()); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((chats, error) -> SwingUtilities.invokeLater(() -> {
      if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
      if (error != null || chats == null) {
        appendSystem("Kunde inte hämta sparade chattar. Kontrollera att agenten är ansluten till 2c8.");
        finishOperation(); return;
      }
      if (chats.isEmpty()) {
        appendSystem("Inga sparade chattar för det här repot på den anslutna 2c8-adressen. Det kan också bero på att "
            + "JAIne inte är anslutet till 2c8. Bara chattar som förs i webbvyn sparas, när sparande är påslaget "
            + "i dess inställningar. Chattar som förs här sparas inte.");
        finishOperation(); return;
      }
      Object choice = modelChooser.choose(this, chats.toArray(), chats.get(0));
      if (!(choice instanceof AgentClient.SavedChat chat) || !chats.contains(chat)
          || !providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
      if (sessionId != null && JOptionPane.showConfirmDialog(this,
          "Den sparade chatten öppnas i en ny session och den aktuella chatten lämnas. Fortsätta?",
          "Sparad chatt", JOptionPane.OK_CANCEL_OPTION) != JOptionPane.OK_OPTION) {
        finishOperation(); return;
      }
      CompletableFuture.supplyAsync(() -> {
        try { return client.openSavedChat(target, repo.id(), chat); }
        catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
      }).whenComplete((opened, openError) -> SwingUtilities.invokeLater(() -> {
        if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
        finishOperation();
        if (openError != null || opened == null) {
          appendSystem("Kunde inte öppna chatten. Kontrollera inloggningen till " + chat.provider() + ".");
          return;
        }
        sessionId = opened.sessionId();
        sessionProvider = opened.provider();
        sessionRepositoryId = repo.id();
        modelGeneration.incrementAndGet();
        projectGeneration.incrementAndGet();
        clearChatSource();
        modelLabel.setText("Modell: " + opened.provider() + " / " + opened.model());
        projectLabel.setText("Projekt: ingen koppling");
        history.setText("");
        appendSystem("Sparad chatt öppnad. Modellen ser de senaste meddelandena. Nya meddelanden här sparas inte.");
        for (AgentClient.HistoryTurn turn : opened.turns()) {
          if ("user".equals(turn.role())) appendUser(turn.content()); else appendAssistant(turn.content());
        }
      }));
    }));
  }

  private void configureAgent() {
    JTextField address = new JTextField(JaineConfig.agentBaseUrl());
    JPasswordField token = new JPasswordField();
    JPanel fields = new JPanel(new java.awt.GridLayout(0, 1));
    fields.add(new JLabel("Agentadress"));
    fields.add(address);
    fields.add(new JLabel("Agenttoken (sparas bara i minnet)"));
    fields.add(token);
    if (JOptionPane.showConfirmDialog(this, fields, "Anslut agent", JOptionPane.OK_CANCEL_OPTION)
        != JOptionPane.OK_OPTION) return;
    char[] password = token.getPassword();
    try {
      JaineConfig.connect(address.getText(), new String(password));
    } catch (IllegalArgumentException ex) {
      appendSystem(ex.getMessage());
      return;
    } finally {
      java.util.Arrays.fill(password, '\0');
      token.setText("");
    }
    contextChanged();
    refreshContextLabel();
    status.setText("agent: kontrollerar…");
    refreshAgentStatus();
  }

  private boolean providerStartEpochCurrent(long generation, RepositoryContext repo, AgentClient.AgentTarget target) {
    if (SwingUtilities.isEventDispatchThread()) return providerStartCurrent(generation, repo, target);
    boolean[] current = {false};
    try { SwingUtilities.invokeAndWait(() -> current[0] = providerStartCurrent(generation, repo, target)); }
    catch (Exception ex) { return false; }
    return current[0];
  }

  private void startProviderSession() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    RepositoryContext repo = currentRepository();
    if (repo == null) {
      appendSystem("Ett aktivt repo krävs för att skapa en session.");
      busy.set(false);
      return;
    }
    if (sessionId != null && JOptionPane.showConfirmDialog(this,
        "En ny session startas och den aktuella chatten lämnas. Fortsätta?",
        "Ny session", JOptionPane.OK_CANCEL_OPTION) != JOptionPane.OK_OPTION) {
      busy.set(false);
      return;
    }
    long generation = contextGeneration.get();
    AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      try { return client.providers(target).stream().filter(AgentClient.AvailableProvider::enabled).toList(); }
      catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
    }).whenComplete((providers, error) -> SwingUtilities.invokeLater(() -> {
      if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
      if (error != null || providers == null || providers.isEmpty()) {
        appendSystem("Kunde inte hämta aktiva providers från agenten."); finishOperation(); return;
      }
      Object choice = modelChooser.choose(this, providers.toArray(), providers.get(0));
      if (!(choice instanceof AgentClient.AvailableProvider provider) || !providers.contains(provider)
          || !providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
      if (provider.requiresLogin()) appendSystem("Slutför inloggningen i sidan som öppnas.");
      CompletableFuture.supplyAsync(() -> {
        try {
          if (provider.requiresLogin()) {
            String initialStatus = client.providerLoginStatus(target, provider.id());
            if (!"ready".equals(initialStatus) && !"pending".equals(initialStatus))
              client.beginProviderLogin(target, provider.id());
            boolean ready = "ready".equals(initialStatus);
            for (int i = 0; i < 300; i++) {
              if (ready) break;
              Thread.sleep(1000);
              if (!target.isCurrent() || generation != contextGeneration.get())
                throw new IOException("Kontexten ändrades");
              String status = client.providerLoginStatus(target, provider.id());
              if ("ready".equals(status)) { ready = true; break; }
              if ("failed".equals(status)) throw new IOException("Inloggningen misslyckades");
            }
            if (!ready) throw new IOException("Inloggningen tog för lång tid");
          }
          return client.providerModels(target, provider.id());
        } catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
      }).whenComplete((models, modelError) -> SwingUtilities.invokeLater(() -> {
        if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
        if (modelError != null || models == null || models.isEmpty()) {
          appendSystem("Inloggningen eller hämtningen av modeller misslyckades."); finishOperation(); return;
        }
        Object selected = modelChooser.choose(this, models.toArray(), models.get(0));
        if (!(selected instanceof AgentClient.AvailableModel model) || !models.contains(model)
            || !providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
        String metadata;
        try { metadata = AgentClient.modelMetadata(model); }
        catch (IOException ex) {
          appendSystem("Kunde inte visa modellens metadata."); finishOperation(); return;
        }
        CompletableFuture.supplyAsync(() -> {
          try { return client.createProviderSession(target, repo.id(), provider.id(), model.id(),
              () -> providerStartEpochCurrent(generation, repo, target)); }
          catch (Exception ex) { throw new java.util.concurrent.CompletionException(ex); }
        }).whenComplete((created, createError) -> SwingUtilities.invokeLater(() -> {
          if (!providerStartCurrent(generation, repo, target)) { finishOperation(); return; }
          finishOperation();
          if (createError != null || created == null) {
            appendSystem("Kunde inte skapa providersessionen."); return;
          }
          sessionId = created.sessionId();
          sessionProvider = created.provider();
          sessionRepositoryId = repo.id();
          modelGeneration.incrementAndGet();
          projectGeneration.incrementAndGet();
          clearChatSource();
          modelLabel.setText("Modell: " + created.provider() + " / " + created.model());
          projectLabel.setText("Projekt: ingen koppling");
          history.setText("");
          appendSystem("Ny providersession.");
          appendSystem("Modelldata:\n" + metadata);
        }));
      }));
    }));
  }

  private void chooseModel() {
    applyPendingContextChange();
    if (!busy.compareAndSet(false, true)) return;
    clearChatSource();
    RepositoryContext context = currentRepository();
    String sid = sessionId;
    long generation = contextGeneration.get();
    if (sid == null || context == null || !context.id().equals(sessionRepositoryId)) {
      appendSystem("Skicka först ett meddelande för att skapa en session innan du väljer modell.");
      busy.set(false);
      return;
    }
    modelGeneration.incrementAndGet();
    setBusyUi(true);
    CompletableFuture.supplyAsync(() -> {
      ModelRead read = readModel(sid);
      if (!read.ok()) return new ModelOptions(read, null, read.status());
      try {
        return new ModelOptions(read, client.provider(
            read.selection() == null ? null : read.selection().provider()), 200);
      } catch (AgentClient.ApiException ex) {
        return new ModelOptions(read, null, ex.status());
      } catch (Exception ex) {
        return new ModelOptions(read, null, 0);
      }
    }).whenComplete((options, error) -> SwingUtilities.invokeLater(() -> {
      if (disposed) return;
      if (!sameSession(generation, sid, context.id())) {
        finishOperation();
        return;
      }
      if (error != null || options == null) {
        appendSystem("Kunde inte läsa modellinformationen från agenten.");
        finishOperation();
        return;
      }
      showModel(options.current());
      if (!options.current().ok()) {
        appendSystem(options.errorStatus() == 404
            ? "Sessionen finns inte längre. Starta en ny chatt."
            : "Kunde inte läsa sessionens modell" + apiStatus(options.errorStatus()) + ".");
        finishOperation();
        return;
      }
      AgentClient.Provider provider = options.provider();
      if (provider == null) {
        appendSystem("Kunde inte läsa providers" + apiStatus(options.errorStatus()) + ".");
        finishOperation();
        return;
      }
      if (!provider.enabled()) {
        appendSystem("Providern är inte aktiv i agenten; inget modellval ändrades.");
        finishOperation();
        return;
      }
      if (!"reachable".equals(provider.status())) {
        appendSystem("Providern är inte tillgänglig för modellbyte. Använd Välj provider och modell för en ny session.");
        finishOperation();
        return;
      }
      if (provider.models().isEmpty()) {
        appendSystem("Providern har inga tillgängliga modeller.");
        finishOperation();
        return;
      }
      Object initial = options.current().selection() == null ? provider.models().get(0)
          : options.current().selection().model();
      Object chosen = modelChooser.choose(this, provider.models().toArray(), initial);
      if (chosen == null || !sameSession(generation, sid, context.id())) {
        finishOperation();
        return;
      }
      String model = (String) chosen;
      CompletableFuture.supplyAsync(() -> {
        int postStatus = 0;
        boolean postOk = false;
        try {
          AgentClient.ModelSelection response = client.selectModel(sid, provider.id(), model);
          postOk = response != null && provider.id().equals(response.provider()) && model.equals(response.model());
        } catch (AgentClient.ApiException ex) {
          postStatus = ex.status();
        } catch (Exception ignored) {
          // A failed request may still have reached the agent.
        }
        return new ModelUpdate(readModel(sid), postStatus, postOk);
      }).whenComplete((update, updateError) -> SwingUtilities.invokeLater(() -> {
        if (disposed) return;
        finishOperation();
        if (!sameSession(generation, sid, context.id())) return;
        if (updateError != null || update == null) {
          modelLabel.setText("Modell: okänd (kunde inte läsa sessionen)");
          appendSystem("Modellvalets utgång är okänd. Läs sessionens modell igen.");
          return;
        }
        showModel(update.current());
        if (!update.postOk()) {
          appendSystem(update.postStatus() >= 400 && update.postStatus() < 500
              ? "Modellvalet avvisades" + apiStatus(update.postStatus()) + "; kontrollera sessionens visade val."
              : "Modellvalets utgång är okänd" + apiStatus(update.postStatus()) + "; kontrollera sessionens val.");
        } else if (!update.current().ok()) {
          appendSystem("Valet skickades, men sessionens faktiska modell kunde inte läsas.");
        } else if (update.current().selection() == null
            || !provider.id().equals(update.current().selection().provider())
            || !model.equals(update.current().selection().model())) {
          appendSystem("Sessionens faktiska modell skiljer sig från det begärda valet.");
        } else {
          appendSystem("Sessionens modell har ändrats.");
        }
      }));
    }));
  }

  private static String apiStatus(int status) {
    return status == 0 ? "" : " (HTTP " + status + ")";
  }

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
    modelGeneration.incrementAndGet();
    projectGeneration.incrementAndGet();
    if (SwingUtilities.isEventDispatchThread()) applyPendingContextChange();
    else SwingUtilities.invokeLater(this::applyPendingContextChange);
  }

  private void applyPendingContextChange() {
    // Events can arrive off the EDT, before their queued UI reset is processed.
    long generation = contextGeneration.get();
    if (disposed || displayedContextGeneration == generation) return;
    displayedContextGeneration = generation;
    resetContext();
  }

  private void resetContext() {
    closeHistoryDialog();
    closeArtifactDialog();
    closeSourceDialog();
    closeSourceImportDialog();
    clearChatSource();
    endSessionApproval(sessionId);
    sessionId = null;
    sessionProvider = null;
    sessionModelId = null;
    sessionRepositoryId = null;
    modelLabel.setText("Modell: ingen session");
    projectLabel.setText("Projekt: ingen session");
    history.setText("");
    input.setText("");
    refreshContextLabel();
    appendSystem("Repo eller workspace har ändrats. Ny session.");
    if (pendingSourceImport != null) {
      pendingSourceImportUnknown = true;
      appendSystem("Importens utfall kan vara okänt. Försöket behålls med samma UUID och innehåll. Återuppta endast efter att "
          + "ursprungligt repo, agent och lagring verifierats; adress och token räcker inte.");
    }
  }

  public void dispose() {
    disposed = true;
    follower.stop();
    denyPendingApproval();
    se.conciliate.extensions.ui.Binder activeBinder = binder;
    if (activeBinder != null) activeBinder.removeBinderListener(binderListener);
    pendingSourceImport = null;
    pendingSourceImportUnknown = false;
    Runnable closeDialogs = () -> {
      closeHistoryDialog(); closeArtifactDialog(); closeSourceDialog(); closeSourceImportDialog();
      clearChatSource();
    };
    if (SwingUtilities.isEventDispatchThread()) closeDialogs.run();
    else SwingUtilities.invokeLater(closeDialogs);
    store.removeRepositoryStateListener(repositoryListener);
    try {
      store.getModelStore().removeMTModelStoreListener(mentionModelListener);
      store.getSymbolStore().removeMTSymbolStoreListener(mentionSymbolListener);
    } catch (RuntimeException ignored) {
      // Nothing more to remove.
    }
  }

  private void sendMessage() {
    applyPendingContextChange();
    // A provider and model that are chosen but have no chat yet get one first, then the message is sent.
    if (sessionId == null && !input.getText().trim().isEmpty() && !busy.get()
        && providerBox.getSelectedItem() instanceof AgentClient.AvailableProvider chosenProvider
        && modelBox.getSelectedItem() instanceof AgentClient.AvailableModel chosenModel) {
      startSession(chosenProvider, chosenModel, this::sendMessage);
      return;
    }
    if (!busy.compareAndSet(false, true)) {
      return;
    }
    String message = input.getText().trim();
    if (message.isEmpty()) {
      busy.set(false);
      return;
    }
    SelectedChatSource source = selectedChatSource;
    if (source != null && !sameSourceContext(source.context())) {
      clearChatSource();
      appendSystem("Källvalets kontext har ändrats. Meddelandet skickades inte; välj källan på nytt.");
      busy.set(false);
      return;
    }
    long generation = contextGeneration.get();
    RepositoryContext context = currentRepository();
    if (context == null || generation != contextGeneration.get()
        || generation != displayedContextGeneration) {
      applyPendingContextChange();
      refreshContextLabel();
      appendSystem("Fel: inget aktivt repo med giltigt UUID i 2c8. Meddelandet skickades inte.");
      busy.set(false);
      return;
    }
    refreshContextLabel();
    if (!context.id().equals(sessionRepositoryId)) {
      if (sessionRepositoryId != null) {
        contextChanged();
        appendSystem("Repo ändrades. Meddelandet skickades inte; skriv det på nytt.");
        busy.set(false);
        return;
      }
      endSessionApproval(sessionId);
      sessionId = null;
      sessionProvider = null;
      sessionModelId = null;
      sessionRepositoryId = context.id();
      modelLabel.setText("Modell: ingen session");
      projectGeneration.incrementAndGet();
      projectLabel.setText("Projekt: ingen session");
    }
    RepositoryContext confirmed = currentRepository();
    if (generation != contextGeneration.get() || confirmed == null || !context.id().equals(confirmed.id())) {
      if (generation == contextGeneration.get()) contextChanged();
      else applyPendingContextChange();
      appendSystem("Repo eller workspace ändrades. Meddelandet skickades inte.");
      busy.set(false);
      return;
    }

    final java.util.List<MentionPopup.Mention> mentioned = mentionPopup.take(message);
    input.setText("");
    appendUser(message);
    setBusyUi(true);

    final String sid = sessionId;
    final String expectedProvider = sessionProvider;
    final long requestGeneration = generation;
    clearChatSource();
    startProgress(sid);
    final java.util.List<String> approvedTools = new java.util.concurrent.CopyOnWriteArrayList<>();
    final String[] activeModel = activeModelContext();
    CompletableFuture.supplyAsync(
            () -> {
              try {
                if (source == null && sid != null)
                  return client.chatInteractive(message, sid, context.id(), context.name(),
                      activeModel == null ? null : activeModel[0], activeModel == null ? null : activeModel[1],
                      mentioned, expectedProvider, request -> askApproval(request, approvedTools));
                if (source == null) return client.chat(message, sid, context.id(), context.name(), expectedProvider);
                return client.chatWithSource(message, sid, context.id(), context.name(),
                    source.context().target(), source.context().projectId(), source.sourceId(),
                    () -> sourceEpochCurrent(source.context()), expectedProvider);
              } catch (AgentClient.PreflightException ex) {
                return new AgentClient.ChatResult(0, "", "", java.util.List.of(), ex.getMessage());
              } catch (Exception ex) {
                return new AgentClient.ChatResult(
                    0, source == null && sid != null ? sid : "", "", java.util.List.of(),
                    source == null ? "Kunde inte kontakta agenten"
                        : "Meddelandet med källa kunde inte slutföras. Utfallet kan vara okänt.");
              }
            })
        .whenComplete(
            (result, err) ->
                SwingUtilities.invokeLater(
                    () -> {
                      if (disposed) {
                        stopProgress();
                        return;
                      }
                      applyPendingContextChange();
                      busy.set(false);
                      stopProgress();
                      // The agent may have changed the model, also without the model being read again.
                      invalidateMentions();
                      setBusyUi(false);
                      if (!approvedTools.isEmpty() && (err != null || result == null || result.httpStatus() != 200
                          || (result.error() != null && !result.error().isBlank())))
                        appendSystem("Svaret misslyckades, men godkända anrop kan redan ha utförts: "
                            + String.join(", ", approvedTools) + ". Kontrollera i 2c8 innan du försöker igen.");
                      RepositoryContext current = currentRepository();
                      if (requestGeneration != contextGeneration.get() || current == null || !context.id().equals(current.id())) {
                        if (requestGeneration == contextGeneration.get()) {
                          contextChanged();
                        }
                        appendSystem("Repo eller workspace ändrades under förfrågan. Svaret visas inte; skicka frågan igen.");
                        return;
                      }
                      if (source != null && !sameSourceContext(source.context())) {
                        appendSystem("Kontexten för meddelandet med källa har ändrats. Svaret visas inte; utfallet kan vara okänt.");
                        return;
                      }
                      if (err != null) {
                        appendSystem("Fel: kunde inte kontakta agenten.");
                        status.setText("agent: fel");
                        return;
                      }
                      if (source != null && result.httpStatus() != 0
                          && (result.httpStatus() < 200 || result.httpStatus() >= 300
                          || !sid.equals(result.sessionId()) || result.error() != null
                          || !result.toolsUsed().isEmpty())) {
                        appendSystem("Meddelandet med källa avvisades eller misslyckades" + apiStatus(result.httpStatus())
                            + ". Utfallet kan vara okänt; välj källan på nytt för ett nytt försök.");
                        status.setText("agent: fel");
                        return;
                      }
                      if (result.httpStatus() == 409) {
                        // Keep the current provider choice: never continue silently on another provider.
                        appendSystem("HTTP 409 error: " + (result.error() == null ? ""
                            : result.error().replace(JaineConfig.agentToken(), "[token]")));
                        appendSystem("Sessionen kan inte användas. Välj Töm chatten eller Välj provider och modell.");
                        status.setText("agent: HTTP 409");
                        return;
                      }
                      if (result.sessionId() != null && !result.sessionId().isBlank()) {
                        sessionId = result.sessionId();
                        refreshSessionModel(requestGeneration, sessionId, context.id());
                        refreshSessionProject(requestGeneration, sessionId, context.id());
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
                                + result.error().replace(JaineConfig.agentToken(), "[token]")
                                + (result.toolsUsed().isEmpty()
                                    ? ""
                                    : " (tools: " + result.toolsUsed() + ")"));
                        status.setText("agent: HTTP " + result.httpStatus());
                        return;
                      }
                      if (result.httpStatus() < 200 || result.httpStatus() >= 300) {
                        appendSystem("HTTP " + result.httpStatus() + " — "
                            + result.reply().replace(JaineConfig.agentToken(), "[token]"));
                        status.setText("agent: HTTP " + result.httpStatus());
                        return;
                      }
                      appendAssistant(result.reply());
                      // Followed changes are read again by the follower, also those made here.
                      if (changedModels(approvedTools) && !followChanges.isSelected()) {
                        // The change may not have reached the client yet, so the model is opened again a moment later.
                        javax.swing.Timer later = new javax.swing.Timer(500, e -> {
                          if (!disposed) reopenActiveModel();
                        });
                        later.setRepeats(false);
                        later.start();
                      }
                      if (!result.toolsUsed().isEmpty()) {
                        appendSystem("tools: " + String.join(", ", result.toolsUsed()));
                      }
                      status.setText("agent: OK");
                    }));
  }

  private void setBusyUi(boolean on) {
    send.setEnabled(!on);
    input.setEnabled(!on);
    providerBox.setEnabled(!on);
    modelBox.setEnabled(!on);
    newSession.setEnabled(!on);
    newProviderSession.setEnabled(!on);
    configureAgent.setEnabled(!on);
    chooseModel.setEnabled(!on);
    chooseProject.setEnabled(!on);
    browseArtifacts.setEnabled(!on);
    browseSources.setEnabled(!on);
    selectChatSource.setEnabled(!on);
    refreshSourceImportControls();
    browseHistory.setEnabled(!on);
    browseSavedChats.setEnabled(!on);
    createProject.setEnabled(!on);
    abandonProject.setEnabled(!on && pendingCreation != null);
    refreshSourceImportControls();
    status.setText(on ? "agent: väntar…" : status.getText());
  }

  private void appendUser(String text) {
    boolean had = statusStart >= 0;
    String keep = statusLine;
    clearStatus();
    history.append("Du: " + text + "\n\n");
    history.setCaretPosition(history.getDocument().getLength());
    if (had) showStatus(keep);
  }

  private void appendAssistant(String text) {
    boolean had = statusStart >= 0;
    String keep = statusLine;
    clearStatus();
    history.append("JAIne:\n" + text + "\n\n");
    history.setCaretPosition(history.getDocument().getLength());
    if (had) showStatus(keep);
  }

  private void appendSystem(String text) {
    boolean had = statusStart >= 0;
    String keep = statusLine;
    clearStatus();
    history.append("[" + text + "]\n\n");
    history.setCaretPosition(history.getDocument().getLength());
    if (had) showStatus(keep);
  }
}
