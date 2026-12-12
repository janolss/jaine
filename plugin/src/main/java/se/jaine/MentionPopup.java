package se.jaine;

import java.awt.Color;
import java.awt.Component;
import java.awt.Dimension;
import java.awt.event.KeyAdapter;
import java.awt.event.KeyEvent;
import java.awt.event.MouseAdapter;
import java.awt.event.MouseEvent;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.Supplier;
import javax.swing.DefaultListCellRenderer;
import javax.swing.DefaultListModel;
import javax.swing.Icon;
import javax.swing.JLabel;
import javax.swing.JList;
import javax.swing.JPopupMenu;
import javax.swing.JTextField;
import javax.swing.ListSelectionModel;
import javax.swing.SwingUtilities;
import javax.swing.event.DocumentEvent;
import javax.swing.event.DocumentListener;
import javax.swing.text.BadLocationException;

/**
 * Suggests symbols of the open model when the user types "@" and some letters in the chat field. The
 * chosen symbols are sent with the message, so the agent need not search for them by name.
 */
final class MentionPopup {

  /** A symbol that can be picked. The icon is the symbol's own, or null when it could not be made. */
  record Mention(String uuid, String title, String type, Icon icon) {}

  /** The "@" and the letters after it that are being typed. */
  record Token(int at, String query) {}

  static final int MAX_MATCHES = 10;
  static final int MAX_PICKED = 20;

  private final JTextField input;
  /** The symbols of the open model; null while they are being read. */
  private final Supplier<List<Mention>> source;
  /** Says why there is nothing to choose from, e.g. that the symbols are being read; null if it need not. */
  private final Supplier<String> note;
  private final DefaultListModel<Mention> matches = new DefaultListModel<>();
  private final JList<Mention> list = new JList<>(matches);
  private final JPopupMenu popup = new JPopupMenu();
  private final Map<String, Mention> picked = new LinkedHashMap<>();

  MentionPopup(JTextField input, Supplier<List<Mention>> source, Supplier<String> note) {
    this.input = input;
    this.source = source;
    this.note = note;
    list.setSelectionMode(ListSelectionModel.SINGLE_SELECTION);
    list.setFocusable(false);
    list.setCellRenderer(new Renderer());
    list.addMouseListener(new MouseAdapter() {
      @Override public void mouseClicked(MouseEvent e) {
        int index = list.locationToIndex(e.getPoint());
        if (index >= 0 && matches.get(index).uuid() != null) choose(matches.get(index));
      }
    });
    popup.setFocusable(false);
    popup.add(list);
    input.getDocument().addDocumentListener(new DocumentListener() {
      @Override public void insertUpdate(DocumentEvent e) { later(); }
      @Override public void removeUpdate(DocumentEvent e) { later(); }
      @Override public void changedUpdate(DocumentEvent e) {}
    });
    input.addCaretListener(e -> later());
    input.addKeyListener(new KeyAdapter() {
      @Override public void keyPressed(KeyEvent e) {
        if (!popup.isVisible()) return;
        switch (e.getKeyCode()) {
          case KeyEvent.VK_DOWN -> { move(1); e.consume(); }
          case KeyEvent.VK_UP -> { move(-1); e.consume(); }
          case KeyEvent.VK_ENTER, KeyEvent.VK_TAB -> {
            Mention selected = list.getSelectedValue();
            popup.setVisible(false);
            // With only a note to show, Enter sends the message as usual.
            if (selected != null && selected.uuid() != null) {
              choose(selected);
              e.consume();
            }
          }
          case KeyEvent.VK_ESCAPE -> { popup.setVisible(false); e.consume(); }
          default -> {}
        }
      }
    });
  }

  private void later() {
    SwingUtilities.invokeLater(this::refresh);
  }

  /** Looks at what is being typed again; also called when the symbols have been read. */
  void refresh() {
    Token token = token(input.getText(), input.getCaretPosition());
    if (token == null) {
      popup.setVisible(false);
      return;
    }
    List<Mention> all = source.get();
    matches.clear();
    if (all != null) filter(all, token.query(), MAX_MATCHES).forEach(matches::addElement);
    boolean onlyNote = matches.isEmpty();
    if (onlyNote) {
      String text = note.get();
      if (text == null || text.isBlank()) {
        popup.setVisible(false);
        return;
      }
      matches.addElement(new Mention(null, text, "", null));
    }
    list.setSelectedIndex(onlyNote ? -1 : 0);
    list.setVisibleRowCount(matches.size());
    Dimension size = list.getPreferredScrollableViewportSize();
    size.width = Math.max(260, Math.min(input.getWidth(), 520));
    popup.setPopupSize(size.width + 4, size.height + 4);
    // The field is at the bottom of the panel, so the list opens above it.
    popup.show(input, 0, -(size.height + 6));
    input.requestFocusInWindow();
  }

  private void move(int step) {
    int size = matches.size();
    if (size == 0) return;
    int next = Math.floorMod(list.getSelectedIndex() + step, size);
    list.setSelectedIndex(next);
    list.ensureIndexIsVisible(next);
  }

  private void choose(Mention mention) {
    Token token = token(input.getText(), input.getCaretPosition());
    popup.setVisible(false);
    if (token == null) return;
    try {
      input.getDocument().remove(token.at(), input.getCaretPosition() - token.at());
      input.getDocument().insertString(token.at(), "@" + mention.title() + " ", null);
    } catch (BadLocationException ignored) {
      return;
    }
    picked.put(mention.uuid(), mention);
    input.requestFocusInWindow();
  }

  /** The symbols chosen for this message: those whose name is still in the text. The choice is then cleared. */
  List<Mention> take(String message) {
    List<Mention> used = new ArrayList<>();
    for (Mention mention : picked.values()) {
      if (used.size() < MAX_PICKED && message.contains("@" + mention.title())) used.add(mention);
    }
    picked.clear();
    return used;
  }

  /** The "@word" that ends at the caret, or null. The "@" must start the text or follow a space. */
  static Token token(String text, int caret) {
    if (text == null || caret < 1 || caret > text.length()) return null;
    int start = caret;
    while (start > 0 && !Character.isWhitespace(text.charAt(start - 1)) && text.charAt(start - 1) != '@') start--;
    int at = start - 1;
    if (at < 0 || text.charAt(at) != '@') return null;
    if (at > 0 && !Character.isWhitespace(text.charAt(at - 1))) return null;
    return new Token(at, text.substring(start, caret));
  }

  /** Titles that begin with the query come first, then those that contain it; both in alphabetical order. */
  static List<Mention> filter(List<Mention> all, String query, int limit) {
    String wanted = query.toLowerCase(Locale.ROOT);
    List<Mention> begins = new ArrayList<>();
    List<Mention> contains = new ArrayList<>();
    for (Mention mention : all) {
      String title = mention.title().toLowerCase(Locale.ROOT);
      if (title.startsWith(wanted)) begins.add(mention);
      else if (title.contains(wanted)) contains.add(mention);
    }
    java.util.Comparator<Mention> byTitle = java.util.Comparator.comparing(
        (Mention mention) -> mention.title().toLowerCase(Locale.ROOT)).thenComparing(Mention::uuid);
    begins.sort(byTitle);
    contains.sort(byTitle);
    begins.addAll(contains);
    return begins.size() > limit ? new ArrayList<>(begins.subList(0, limit)) : begins;
  }

  /** The symbol's icon and name. Without an icon the type is written after the name. */
  private static final class Renderer extends DefaultListCellRenderer {
    @Override
    public Component getListCellRendererComponent(JList<?> list, Object value, int index, boolean selected,
        boolean focus) {
      JLabel label = (JLabel) super.getListCellRendererComponent(list, value, index, selected, focus);
      if (value instanceof Mention mention) {
        label.setIcon(mention.icon());
        label.setText(mention.icon() == null && !mention.type().isEmpty()
            ? mention.title() + "  (" + mention.type() + ")" : mention.title());
        label.setToolTipText(mention.type());
        if (!selected) label.setForeground(mention.uuid() == null ? Color.GRAY : Color.DARK_GRAY);
      }
      label.setBorder(javax.swing.BorderFactory.createEmptyBorder(2, 6, 2, 6));
      return label;
    }
  }
}
